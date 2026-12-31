//! Engine-backed integration suite — every bus-shaped flow runs against a
//! real iii engine (binary-worker.md § 9): registration + token gate, resolve
//! precedence, paste-a-key, chat relay, cancellation, abort, restart.
//!
//! **Self-skips** when no engine is available (storage-worker pattern):
//! set `III_ENGINE_BIN=/path/to/iii` or have `iii` on PATH.
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Once};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::protocol::StreamChannelRef;
use iii_sdk::{
    Call, CallRequest, Capture, IIIClient, Observer, ObserverOptions, RegisterFunction, Source,
    register_worker,
};
use llm_router::channels::{create_router_channel, open_sink};
use llm_router::chat::relay::ReadEvent;
use llm_router::config::entry::{ENTRY_ID, read_entry_value, register_entry, write_entry_value};
use llm_router::events::RouterEvents;
use llm_router::provider_scaffold::inputs;
use llm_router::provider_scaffold::registration::typed_async_with_bad_request;
use llm_router::provider_scaffold::router_client::observe_router_ready;
use llm_router::register::register_router;
use llm_router::registry::store::RegistryStore;
use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
use llm_router::types::router::ProviderDeclaration;
use serde_json::{Value, json};

// ── engine bootstrap ── shared with every provider suite (they include this
// same file by path); see tests/support/engine_fixture.rs for what it spawns
// and the skip-vs-fail policy.
#[path = "support/engine_fixture.rs"]
mod engine_fixture;
use engine_fixture::*;

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.into(),
        payload,
        action: None,
        timeout_ms: Some(10_000),
    })
    .await
}

async fn call_until(
    iii: &IIIClient,
    function_id: &str,
    payload: Value,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let value = call(iii, function_id, payload.clone())
            .await
            .unwrap_or_else(|error| panic!("{function_id} failed while polling: {error}"));
        if predicate(&value) {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "{function_id} did not observe the reactive configuration update; last response: {value}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn configuration_entry_uses_default_namespace_from_a_namespaced_worker() {
    let engine = engine_or_skip!();
    let mut options = test_init_options();
    options.namespace = Some("llm-router-namespace-test".into());
    let router = register_worker(&engine.url, options);

    register_entry(&router, &BTreeMap::new())
        .await
        .expect("configuration entry registers in the engine namespace");
    assert_eq!(read_entry_value(&router).await.unwrap(), Value::Null);

    let value = json!({ "settings": { "retry_max": 4 } });
    write_entry_value(&router, value.clone())
        .await
        .expect("configuration entry updates in the engine namespace");
    assert_eq!(read_entry_value(&router).await.unwrap(), value);

    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn legacy_provider_prompts_are_removed_before_closed_schema_registration() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    let stored = json!({
        "default_provider": "custom",
        "providers": {
            "custom": {
                "api_key": "${CUSTOM_KEY:secret}",
                "region": "us-east-1",
                "system_prompt": "legacy prompt"
            }
        }
    });
    call(
        &router,
        "configuration::register",
        json!({
            "id": ENTRY_ID,
            "name": "LLM Router",
            "description": "Legacy router configuration.",
            "schema": { "type": "object", "additionalProperties": true },
            "initial_value": stored
        }),
    )
    .await
    .expect("legacy configuration registers");

    let mut schemas = BTreeMap::new();
    schemas.insert(
        "custom".to_string(),
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "api_key": { "type": "string", "writeOnly": true },
                "region": { "type": "string" }
            }
        }),
    );
    register_entry(&router, &schemas)
        .await
        .expect("closed provider schema accepts the migrated value");

    let raw = call(
        &router,
        "configuration::get",
        json!({ "id": ENTRY_ID, "raw": true }),
    )
    .await
    .expect("migrated configuration remains readable");
    assert_eq!(
        raw["value"],
        json!({
            "default_provider": "custom",
            "providers": {
                "custom": {
                    "api_key": "${CUSTOM_KEY:secret}",
                    "region": "us-east-1"
                }
            }
        })
    );

    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn router_channel_creation_uses_default_namespace_from_a_namespaced_worker() {
    let engine = bare_engine_or_skip!();
    let mut options = test_init_options();
    options.namespace = Some("llm-router-namespace-test".into());
    let router = register_worker(&engine.url, options);

    let channel = create_router_channel(&router)
        .await
        .expect("static engine channel factory resolves in default");
    assert!(!channel.writer_ref.channel_id.is_empty());
    channel.writer.close();
    channel.reader.close();

    router.shutdown();
}

/// What `llm_router::channels` logs at `info` and above, in every test here.
fn stream_log() -> &'static Mutex<Vec<u8>> {
    static LOG: LazyLock<Mutex<Vec<u8>>> = LazyLock::new(Mutex::default);
    static ON: Once = Once::new();
    struct Lines;
    impl std::io::Write for Lines {
        fn write(&mut self, line: &[u8]) -> std::io::Result<usize> {
            LOG.lock().unwrap().extend_from_slice(line);
            Ok(line.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    ON.call_once(|| {
        tracing_subscriber::fmt()
            .with_env_filter("llm_router::channels=info")
            .with_ansi(false)
            .with_writer(|| Lines)
            .init();
    });
    &LOG
}

/// The lines so far about the stream `channel_id`.
fn logged(channel_id: &str) -> Vec<String> {
    let log = String::from_utf8(stream_log().lock().unwrap().clone()).unwrap();
    let about = log.lines().filter(|line| line.contains(channel_id));
    about.map(str::to_string).collect()
}

/// Prevents: a warning after an answer that arrived whole, which hides those
/// about an answer that did not (review of #3365).
#[tokio::test(flavor = "multi_thread")]
async fn only_an_answer_that_broke_off_is_logged() {
    stream_log();
    let engine = bare_engine_or_skip!();
    let iii = register_worker(&engine.url, test_init_options());
    // As a provider does: through `open_sink`, from a worker of its own.
    let provider = register_worker(&engine.url, test_init_options());
    let answers = move |_: Value| {
        let (iii, provider) = (iii.clone(), provider.clone());
        async move {
            let mut channel = create_router_channel(&iii).await?;
            let sink = open_sink(&provider, &channel.writer_ref).await?;
            for frame in ["one", "two", "done"] {
                sink.send(frame)
                    .map_err(|e| Error::Handler(e.to_string()))?;
            }
            sink.close();
            // The relay stops at the last frame, and its handler returns.
            loop {
                match channel.reader.next(Duration::from_secs(10)).await {
                    ReadEvent::Msg(frame) if frame == "done" => break,
                    ReadEvent::Msg(_) => {}
                    _ => return Err(Error::Handler("the answer is not whole".into())),
                }
            }
            channel.reader.close();
            Ok::<Value, Error>(json!(channel.writer_ref.channel_id))
        }
    };
    let caller = register_worker(&engine.url, test_init_options());
    caller.register_function("test::answers", RegisterFunction::new_async(answers));
    // The engine hears of the function a moment later.
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Err(error) = call(&caller, "test::answers", json!({})).await {
        assert!(Instant::now() < deadline, "{error}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let mut whole = Vec::new();
    for _ in 0..60 {
        let id = call(&caller, "test::answers", json!({})).await.unwrap();
        whole.push(id.as_str().unwrap().to_string());
    }
    // Their tasks end after the answer.
    tokio::time::sleep(Duration::from_millis(500)).await;
    for id in &whole {
        assert_eq!(logged(id), [""; 0]);
    }

    let mut channel = create_router_channel(&caller).await.unwrap();
    let id = channel.writer_ref.channel_id.clone();
    let writer = open_writer(&channel.writer_ref);
    writer.bind(&caller);
    writer.send_text("one").await.unwrap();
    writer.abort("the provider broke").await.unwrap();
    while let ReadEvent::Msg(_) = channel.reader.next(Duration::from_secs(10)).await {}
    tokio::time::sleep(Duration::from_millis(200)).await;
    let lines = logged(&id);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("reading an answer failed"), "{lines:?}");
    caller.shutdown();
}

/// A provider's input declaration rides its stream function's registration
/// metadata, and `engine::functions::info` hands it back for the function
/// id, so a reader learns it from the build serving that id. A function
/// registered without one reads back as no declaration.
#[tokio::test(flavor = "multi_thread")]
async fn engine_functions_info_returns_a_stream_functions_input_declaration() {
    use llm_router::provider_scaffold::inputs::{declared, with_mappings};
    use llm_router::types::inputs::{InputKind, InputMapping, InputTransport};
    const MAPPINGS: &[InputMapping] = &[
        InputMapping::new("chat_completions", InputKind::Text, InputTransport::Inline),
        InputMapping::new("chat_completions", InputKind::Image, InputTransport::Inline),
    ];
    let engine = bare_engine_or_skip!();
    let iii = register_worker(&engine.url, test_init_options());
    let handler =
        || RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(json!({})) });
    iii.register_function(
        "provider::declares::stream",
        handler().metadata(with_mappings(json!({ "internal": true }), MAPPINGS)),
    );
    iii.register_function("provider::silent::stream", handler());
    let info = |id: &'static str| {
        let iii = iii.clone();
        async move {
            call_until(
                &iii,
                "engine::functions::info",
                json!({ "function_ids": [id] }),
                // until the registration has landed: an earlier answer is `not_found`
                |value| {
                    value["functions"][0]["function_id"] == id
                        && value["functions"][0].get("error").is_none()
                },
            )
            .await["functions"][0]
                .clone()
        }
    };
    let declares = info("provider::declares::stream").await;
    assert_eq!(declares["metadata"]["internal"], true);
    assert_eq!(
        declared(declares.get("metadata")).as_deref(),
        Some(MAPPINGS)
    );
    let silent = info("provider::silent::stream").await;
    assert_eq!(declared(silent.get("metadata")), None);
    iii.shutdown();
}

/// Video and document blocks are refused at the router's door, and audio for
/// a model that documents none, for `router::complete` and
/// `router::count_tokens`, before any provider function runs: mixed with
/// text, and inside a nested function result.
/// Text, images and block-shaped JSON inside a function call's arguments
/// still reach the provider.
#[tokio::test(flavor = "multi_thread")]
async fn media_blocks_are_refused_before_any_provider_function_runs() {
    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
    let counter = register_worker(&engine.url, test_init_options());
    let count_calls = Arc::new(AtomicU64::new(0));
    let counted = count_calls.clone();
    counter.register_function(
        "provider::real::count_tokens",
        RegisterFunction::new_async(move |_: Value| {
            counted.fetch_add(1, Ordering::SeqCst);
            async {
                Ok::<Value, Error>(
                    json!({ "model": "live-1", "tokens": 7, "estimator": "provider" }),
                )
            }
        }),
    );
    let consumer = register_worker(&engine.url, test_init_options());
    let user = |content: Value| json!({ "role": "user", "timestamp": 1, "content": content });
    let called = |id: &str, arguments: Value| {
        json!({ "role": "assistant", "timestamp": 2, "stop_reason": "function_call",
                "model": "live-1", "provider": "real",
                "content": [{ "type": "function_call", "id": id, "function_id": "probe::look",
                              "arguments": arguments }] })
    };
    let result = |id: &str, content: Value| {
        json!({ "role": "function_result", "timestamp": 3, "function_call_id": id,
                "function_id": "probe::look", "details": {}, "is_error": false,
                "content": content })
    };
    let secret = "c2VjcmV0";
    let refused = [
        (
            json!([user(json!([
                { "type": "text", "text": "listen" },
                { "type": "audio", "mime": "audio/wav", "data": secret },
            ]))]),
            "messages[0].content[1]",
        ),
        (
            json!([
                user(json!([{ "type": "text", "text": "look" }])),
                called("c1", json!({})),
                result(
                    "c1",
                    json!([{ "type": "function_result", "function_call_id": "c1",
                                      "content": [{ "type": "video", "mime": "video/mp4", "data": secret }] }])
                ),
            ]),
            "messages[2].content[0].content[0]",
        ),
        (
            json!([user(json!([{
                "type": "function_result", "function_call_id": "c1",
                "content": [["audio", "audio/wav", secret]]
            }]))]),
            "messages[0].content[0].content[0]",
        ),
        (
            json!([user(
                json!([{ "type": "document", "mime": "application/pdf", "data": secret }])
            )]),
            "messages[0].content[0]",
        ),
    ];
    // The counter is live before any refusal, so a zero count below means
    // the router refused, not that nothing was there to call.
    call_until(
        &consumer,
        "engine::functions::info",
        json!({ "function_ids": ["provider::real::count_tokens"] }),
        |value| {
            value["functions"][0].get("error").is_none()
                && value["functions"][0]["function_id"] == "provider::real::count_tokens"
        },
    )
    .await;
    for (messages, path) in refused {
        for function in ["router::complete", "router::count_tokens"] {
            let error = call(
                &consumer,
                function,
                json!({ "model": "live-1", "messages": messages.clone() }),
            )
            .await
            .expect_err("media is refused");
            assert_eq!(
                remote_code(&error),
                "router/invalid_request",
                "{function}: {error:?}"
            );
            let said = error.to_string();
            assert!(said.contains(path), "{function}: {said}");
            assert!(!said.contains(secret), "{function} echoed content: {said}");
        }
    }
    assert_eq!(
        provider.stream_calls.load(Ordering::SeqCst),
        0,
        "no stream call on refused media"
    );
    assert_eq!(
        count_calls.load(Ordering::SeqCst),
        0,
        "no counter call on refused media"
    );

    // The negative control: block-shaped JSON in a call's arguments is not
    // media, and text and images go through as before.
    let lookalike = json!([
        user(json!([
            { "type": "text", "text": "look" },
            { "type": "image", "mime": "image/png", "data": "AA==" },
        ])),
        called(
            "c2",
            json!({ "type": "audio", "data": secret,
                             "content": [{ "type": "video", "data": secret }] })
        ),
        result(
            "c2",
            json!([{ "type": "text", "text": "{\"type\":\"document\"}" }])
        ),
    ]);
    let completed = call(
        &consumer,
        "router::complete",
        json!({ "model": "live-1", "messages": lookalike.clone() }),
    )
    .await
    .expect("lookalike JSON in arguments is not media");
    assert_eq!(completed["message"]["content"][0]["text"], "live");
    assert_eq!(provider.stream_calls.load(Ordering::SeqCst), 1);
    let count = call(
        &consumer,
        "router::count_tokens",
        json!({ "model": "live-1", "messages": lookalike }),
    )
    .await
    .expect("lookalike JSON in arguments counts");
    assert_eq!(count["tokens"], 7, "{count}");
    assert_eq!(count_calls.load(Ordering::SeqCst), 1);

    counter.shutdown();
    consumer.shutdown();
    router_iii.shutdown();
}

/// Answers each stream call with one completed message, and keeps the
/// `messages` it was sent. The first call can instead fail with a retryable
/// error once `before_error` has run.
fn listening_stream(
    received: Arc<std::sync::Mutex<Vec<Value>>>,
    before_error: Option<Arc<dyn Fn() -> futures::future::BoxFuture<'static, ()> + Send + Sync>>,
) -> RegisterFunction {
    RegisterFunction::new_async(move |input: Value| {
        let first = {
            let mut received = received.lock().unwrap();
            received.push(input["messages"].clone());
            received.len() == 1
        };
        let before_error = before_error.clone().filter(|_| first);
        async move {
            let writer_ref: StreamChannelRef = serde_json::from_value(input["writer_ref"].clone())
                .map_err(|error| Error::Serde(error.to_string()))?;
            let writer = open_writer(&writer_ref);
            let mut message = json!({
                "role": "assistant", "content": [{ "type": "text", "text": "heard" }],
                "stop_reason": "end", "model": input["model"], "provider": "ears", "timestamp": 2
            });
            let frame = if let Some(before_error) = before_error {
                before_error().await;
                message["content"] = json!([]);
                message["stop_reason"] = json!("error");
                message["error_message"] = json!("retry once");
                message["error_kind"] = json!("rate_limited");
                json!({ "type": "error", "error": message })
            } else {
                json!({ "type": "done", "message": message })
            };
            writer
                .send_text(&frame.to_string())
                .await
                .map_err(|error| Error::Handler(error.to_string()))?;
            let _ = writer.close().await;
            Ok::<Value, Error>(json!({ "ok": true }))
        }
    })
}

/// Waits until the engine serves `provider::ears::stream` with `declared`
/// as its input list.
async fn ears_serve(iii: &IIIClient, declared: Option<&[InputMapping]>) {
    call_until(
        iii,
        "engine::functions::info",
        json!({ "function_ids": ["provider::ears::stream"] }),
        |value| {
            let entry = &value["functions"][0];
            entry["function_id"] == "provider::ears::stream"
                && entry.get("error").is_none()
                && inputs::declared(entry.get("metadata")).as_deref() == declared
        },
    )
    .await;
}

/// `hears` documents inline audio on `responses`; `reads` documents nothing.
async fn declare_ears(iii: &IIIClient) {
    let model = |id: &str| json!({ "id": id, "provider": "ears", "context_window": 1_000, "max_output_tokens": 100 });
    let mut hears = model("hears");
    hears["inputs"] =
        json!({ "responses": { "kinds": { "audio": { "inline": { "supported": "yes" } } } } });
    call(
        iii,
        "router::provider::register",
        json!({ "id": "ears", "models": [hears, model("reads")] }),
    )
    .await
    .expect("provider registers");
}

const HEARS_ON_RESPONSES: &[InputMapping] = &[InputMapping::new(
    "responses",
    InputKind::Audio,
    InputTransport::Inline,
)];
const HEARS_ON_CHAT: &[InputMapping] = &[InputMapping::new(
    "chat_completions",
    InputKind::Audio,
    InputTransport::Inline,
)];

fn recording() -> Value {
    json!([{ "role": "user", "timestamp": 1, "content": [
        { "type": "text", "text": "who speaks?" },
        { "type": "audio", "mime": "audio/wav", "data": "c2VjcmV0" },
    ] }])
}

/// Audio reaches the provider only for a model whose entry documents it and
/// while the build serving the call declares it on the same route. Text to
/// the same provider never depends on that, and a token count takes no audio.
#[tokio::test(flavor = "multi_thread")]
async fn audio_goes_only_to_a_model_and_a_build_that_both_take_it() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    let provider = register_worker(&engine.url, test_init_options());
    let consumer = register_worker(&engine.url, test_init_options());
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let complete = |model: &'static str, messages: Value| {
        let consumer = consumer.clone();
        async move {
            call(
                &consumer,
                "router::complete",
                json!({ "model": model, "messages": messages }),
            )
            .await
        }
    };

    // What a chat asks before it offers a recording.
    let supports = |model: &'static str| {
        let consumer = consumer.clone();
        async move {
            let asked = json!({ "id": model, "capability": "audio_input" });
            let answer = call(&consumer, "router::models::supports", asked).await;
            answer.expect("supports answers")["supported"] == true
        }
    };

    declare_ears(&provider).await;
    let mut calls = 0;
    // The build changes while the model's entry and the provider's
    // registration stay the same.
    for (declared, takes_it) in [
        (Some(HEARS_ON_RESPONSES), true),
        (Some(HEARS_ON_CHAT), false),
        (Some(&[][..]), false),
        (None, false),
    ] {
        let stream = listening_stream(received.clone(), None);
        let stream = match declared {
            Some(declared) => stream.metadata(inputs::with_mappings(json!({}), declared)),
            None => stream,
        };
        let serving = provider.register_function("provider::ears::stream", stream);
        ears_serve(&provider, declared).await;
        assert_eq!(supports("hears").await, takes_it, "{declared:?}");
        assert!(!supports("reads").await, "{declared:?}");

        let answer = complete("hears", recording()).await;
        if takes_it {
            let answer = answer.expect("documented and declared audio is sent");
            assert_eq!(answer["message"]["content"][0]["text"], "heard");
            calls += 1;
            assert_eq!(received.lock().unwrap().last(), Some(&recording()));
        } else {
            let error = answer.expect_err("a build that does not map it gets no audio");
            assert_eq!(remote_code(&error), "router/invalid_request", "{error:?}");
            let said = error.to_string();
            assert!(said.contains("messages[0].content[1]: audio"), "{said}");
            assert!(!said.contains("c2VjcmV0"), "echoed content: {said}");
        }
        let error = complete("reads", recording())
            .await
            .expect_err("a model that documents no audio gets none");
        assert_eq!(remote_code(&error), "router/invalid_request", "{error:?}");
        assert_eq!(received.lock().unwrap().len(), calls, "{declared:?}");

        let text = json!([{ "role": "user", "timestamp": 1,
                            "content": [{ "type": "text", "text": "hi" }] }]);
        complete("reads", text).await.expect("text goes through");
        calls += 1;
        assert_eq!(received.lock().unwrap().len(), calls, "{declared:?}");
        serving.unregister();
    }

    let error = call(
        &consumer,
        "router::count_tokens",
        json!({ "model": "hears", "messages": recording() }),
    )
    .await
    .expect_err("a count takes no audio");
    assert_eq!(remote_code(&error), "router/invalid_request", "{error:?}");

    // Nobody serves the function now: not sent, and worth another try.
    call_until(
        &consumer,
        "engine::functions::info",
        json!({ "function_ids": ["provider::ears::stream"] }),
        |value| value["functions"][0].get("error").is_some(),
    )
    .await;
    assert!(!supports("hears").await, "nobody serves it");
    let error = complete("hears", recording())
        .await
        .expect_err("not served");
    assert_eq!(
        remote_code(&error),
        "router/provider_unavailable",
        "{error:?}"
    );
    assert_eq!(received.lock().unwrap().len(), calls);

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

/// The build is asked before every attempt: one replaced by a build without
/// the declaration between two attempts gets no second copy of the audio.
#[tokio::test(flavor = "multi_thread")]
async fn a_retry_asks_the_build_that_serves_it_before_sending_audio_again() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    let provider = register_worker(&engine.url, test_init_options());
    let consumer = register_worker(&engine.url, test_init_options());
    let received = Arc::new(std::sync::Mutex::new(Vec::new()));
    let older = Arc::new(std::sync::Mutex::new(Vec::new()));

    let serving: Arc<std::sync::Mutex<Option<iii_sdk::runtime::FunctionRef>>> = Arc::default();
    let replace = {
        let (iii, serving, older) = (provider.clone(), serving.clone(), older.clone());
        Arc::new(move || {
            let (iii, serving, older) = (iii.clone(), serving.clone(), older.clone());
            Box::pin(async move {
                serving
                    .lock()
                    .unwrap()
                    .take()
                    .expect("registered")
                    .unregister();
                iii.register_function("provider::ears::stream", listening_stream(older, None));
                ears_serve(&iii, None).await;
            }) as futures::future::BoxFuture<'static, ()>
        })
    };
    *serving.lock().unwrap() = Some(
        provider.register_function(
            "provider::ears::stream",
            listening_stream(received.clone(), Some(replace))
                .metadata(inputs::with_mappings(json!({}), HEARS_ON_RESPONSES)),
        ),
    );
    ears_serve(&provider, Some(HEARS_ON_RESPONSES)).await;
    declare_ears(&provider).await;

    let error = call(
        &consumer,
        "router::complete",
        json!({ "model": "hears", "messages": recording() }),
    )
    .await
    .expect_err("the second attempt is refused");
    assert_eq!(remote_code(&error), "router/invalid_request", "{error:?}");
    assert_eq!(received.lock().unwrap().len(), 1, "the first attempt ran");
    assert_eq!(
        older.lock().unwrap().len(),
        0,
        "the older build got nothing"
    );

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

/// A provider registered through the media guard refuses an undeclared
/// audio block on a direct call, without running its handler, and runs it
/// for text.
#[tokio::test(flavor = "multi_thread")]
async fn a_guarded_provider_function_refuses_media_without_running() {
    use llm_router::provider_scaffold::registration::{sdk_decode_error, typed_async_with_inputs};
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Input {
        #[allow(dead_code)]
        messages: Vec<Value>,
    }
    let engine = bare_engine_or_skip!();
    let iii = register_worker(&engine.url, test_init_options());
    let calls = Arc::new(AtomicU64::new(0));
    let counted = calls.clone();
    iii.register_function(
        "provider::guarded::stream",
        typed_async_with_inputs(
            move |_: Input| {
                counted.fetch_add(1, Ordering::SeqCst);
                async { Ok::<Value, Error>(json!({ "ok": true })) }
            },
            sdk_decode_error,
            |e: serde_json::Error| Error::Handler(format!("provider/invalid_request: {e}")),
            &[],
        ),
    );
    call_until(
        &iii,
        "engine::functions::info",
        json!({ "function_ids": ["provider::guarded::stream"] }),
        |value| {
            value["functions"][0].get("error").is_none()
                && value["functions"][0]["function_id"] == "provider::guarded::stream"
        },
    )
    .await;
    let user = |content: Value| json!({ "messages": [{ "role": "user", "timestamp": 1, "content": content }] });
    let refused = call(
        &iii,
        "provider::guarded::stream",
        user(json!([
            { "type": "text", "text": "hi" },
            { "type": "audio", "mime": "audio/wav", "data": "c2VjcmV0" },
        ])),
    )
    .await
    .expect_err("audio refused");
    let said = refused.to_string();
    assert!(
        said.contains("messages[0].content[1]: audio input is not accepted"),
        "{said}"
    );
    assert!(!said.contains("c2VjcmV0"), "{said}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "the handler never ran");
    call(
        &iii,
        "provider::guarded::stream",
        user(json!([{ "type": "text", "text": "hi" }])),
    )
    .await
    .expect("text runs");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    iii.shutdown();
}

/// Register the minimal state surface on a bare engine and fail exactly one
/// numbered write. Used to prove router stores do not publish uncommitted
/// in-memory state when persistence rejects a mutation.
async fn start_flaky_state(url: &str, fail_on_set_call: u64) -> (IIIClient, Arc<AtomicU64>) {
    let iii = register_worker(url, test_init_options());
    let values = Arc::new(std::sync::Mutex::new(HashMap::<String, Value>::new()));
    let get_values = values.clone();
    iii.register_function(
        "state::get",
        RegisterFunction::new_async(move |input: Value| {
            let values = get_values.clone();
            async move {
                let key = input["key"].as_str().unwrap_or_default();
                Ok::<Value, Error>(values.lock().unwrap().get(key).cloned().unwrap_or_default())
            }
        }),
    );
    let set_calls = Arc::new(AtomicU64::new(0));
    let calls = set_calls.clone();
    let set_values = values;
    iii.register_function(
        "state::set",
        RegisterFunction::new_async(move |input: Value| {
            let call = calls.fetch_add(1, Ordering::SeqCst) + 1;
            let values = set_values.clone();
            async move {
                if call == fail_on_set_call {
                    Err(Error::Handler("injected state write failure".into()))
                } else {
                    let key = input["key"].as_str().unwrap_or_default().to_string();
                    values.lock().unwrap().insert(key, input["value"].clone());
                    Ok::<Value, Error>(json!({ "ok": true }))
                }
            }
        }),
    );
    call_until(
        &iii,
        "engine::functions::list",
        json!({ "include_internal": true }),
        |value| {
            value["functions"].as_array().is_some_and(|functions| {
                ["state::get", "state::set"].iter().all(|id| {
                    functions
                        .iter()
                        .any(|function| function["function_id"] == *id)
                })
            })
        },
    )
    .await;
    (iii, set_calls)
}

fn remote_code(err: &Error) -> &str {
    match err {
        Error::Remote { code, .. } => code,
        _ => "",
    }
}

// ── live provider helper ────────────────────────────────────────────────────

#[derive(Clone, Default)]
struct ProviderOptions {
    ping_forever: bool,
    /// Send no `start` frame, so nothing reaches the caller before the pings.
    skip_start: bool,
    /// Close the stream right after `start`, with no terminal frame.
    eof_after_start: bool,
    /// Keep the function handler alive after the terminal frame. A compliant
    /// router must complete from the stream terminal, not this RPC lifetime.
    done_linger_ms: Option<u64>,
    credential_env_var: Option<String>,
    supports_model_listing: bool,
    /// model ids returned by provider::real::refresh_models
    discovered: Vec<String>,
}

struct LiveProvider {
    iii: IIIClient,
    token: String,
    stream_calls: Arc<AtomicU64>,
    /// `provider::real::on_router_ready` invocations (restart / credential nudges).
    ready_calls: Arc<AtomicU64>,
    write_failed: Arc<AtomicBool>,
    fail_at_ms: Arc<AtomicU64>,
}

fn live_provider_declaration(opts: &ProviderOptions, token: Option<String>) -> Value {
    let mut payload = json!({
        "id": "real",
        "credential_env_var": opts.credential_env_var,
        "defaults": { "api_url": "https://api.example.test/v1", "max_tokens": 8192 },
        "supports_model_listing": opts.supports_model_listing,
        "models": [{ "id": "live-1", "provider": "real", "context_window": 100000, "max_output_tokens": 8192 }]
    });
    if let Some(token) = token {
        payload["token"] = json!(token);
    }
    payload
}

/// A live provider worker on its own connection: registers
/// provider::real::stream (+ refresh_models) and declares itself.
async fn start_live_provider(url: &str, opts: ProviderOptions) -> LiveProvider {
    let iii = register_worker(url, test_init_options());
    let write_failed = Arc::new(AtomicBool::new(false));
    let fail_at_ms = Arc::new(AtomicU64::new(0));
    let stream_calls = Arc::new(AtomicU64::new(0));
    let token_cell: Arc<std::sync::Mutex<Option<String>>> = Arc::default();

    let wf = write_failed.clone();
    let fam = fail_at_ms.clone();
    let calls = stream_calls.clone();
    let ping_forever = opts.ping_forever;
    let skip_start = opts.skip_start;
    let eof_after_start = opts.eof_after_start;
    let done_linger_ms = opts.done_linger_ms;
    iii.register_function(
        "provider::real::stream",
        RegisterFunction::new_async(move |input: Value| {
            let (wf, fam) = (wf.clone(), fam.clone());
            let calls = calls.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let r: StreamChannelRef =
                    serde_json::from_value(input["writer_ref"].clone())
                        .map_err(|e| Error::Serde(e.to_string()))?;
                let writer = open_writer(&r);
                let model = input["model"].clone();
                let start = json!({ "type": "start", "partial": { "role": "assistant", "content": [], "stop_reason": "end", "model": model, "provider": "real", "timestamp": 1 } });
                if !skip_start {
                    writer
                        .send_text(&start.to_string())
                        .await
                        .map_err(|e| Error::Handler(e.to_string()))?;
                }
                if eof_after_start {
                    let _ = writer.close().await;
                    return Ok(json!({ "ok": true }));
                }
                if ping_forever {
                    let begun = Instant::now();
                    loop {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        if writer
                            .send_text(&json!({ "type": "ping" }).to_string())
                            .await
                            .is_err()
                        {
                            wf.store(true, Ordering::SeqCst);
                            fam.store(begun.elapsed().as_millis() as u64, Ordering::SeqCst);
                            return Ok(json!({ "ok": true, "status": "aborted" }));
                        }
                    }
                }
                // Slim streaming shape (contract: deltas carry no partial;
                // boundary frames carry the cumulative snapshot).
                let message = json!({
                    "role": "assistant", "content": [{ "type": "text", "text": "live" }],
                    "stop_reason": "end", "model": model, "provider": "real", "timestamp": 2
                });
                let start_snapshot = json!({
                    "role": "assistant", "content": [], "stop_reason": "end",
                    "model": model, "provider": "real", "timestamp": 1
                });
                for frame in [
                    json!({ "type": "text_start", "partial": start_snapshot }),
                    json!({ "type": "text_delta", "delta": "li" }),
                    json!({ "type": "text_delta", "delta": "ve" }),
                    json!({ "type": "text_end", "partial": message }),
                    json!({ "type": "done", "message": message }),
                ] {
                    writer
                        .send_text(&frame.to_string())
                        .await
                        .map_err(|e| Error::Handler(e.to_string()))?;
                }
                let _ = writer.close().await;
                if let Some(delay_ms) = done_linger_ms {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                Ok(json!({ "ok": true }))
            }
        }),
    );

    if !opts.discovered.is_empty() {
        let iii2 = iii.clone();
        let token_for_refresh = token_cell.clone();
        let discovered = opts.discovered.clone();
        iii.register_function(
            "provider::real::refresh_models",
            RegisterFunction::new_async(move |_input: Value| {
                let iii = iii2.clone();
                let token = token_for_refresh.lock().unwrap().clone();
                let models: Vec<Value> = discovered
                    .iter()
                    .map(|id| json!({ "id": id, "provider": "real", "context_window": 100000, "max_output_tokens": 8192, "supports_vision": true }))
                    .collect();
                async move {
                    iii.call(CallRequest {
                        function_id: "router::models::reconcile".into(),
                        payload: json!({ "provider": "real", "token": token, "models": models }),
                        action: None,
                        timeout_ms: Some(5000),
                    })
                    .await?;
                    Ok::<Value, Error>(json!({ "ok": true }))
                }
            }),
        );
    }

    // Match the production provider lifecycle: a deterministic ready handler,
    // the target of the provider's observer of router::on-ready, which a
    // restarted router also calls directly when it rediscovers this
    // still-live provider.
    let iii_ready = iii.clone();
    let token_for_ready = token_cell.clone();
    let opts_for_ready = opts.clone();
    let ready_calls = Arc::new(AtomicU64::new(0));
    let ready_count = ready_calls.clone();
    iii.register_function(
        "provider::real::on_router_ready",
        RegisterFunction::new_async(move |_input: Value| {
            let iii = iii_ready.clone();
            let token = token_for_ready.lock().unwrap().clone();
            let opts = opts_for_ready.clone();
            ready_count.fetch_add(1, Ordering::SeqCst);
            async move {
                let token = token.ok_or_else(|| {
                    Error::Handler("provider ready handler has no registration token".into())
                })?;
                iii.call(CallRequest {
                    function_id: "router::provider::register".into(),
                    payload: live_provider_declaration(&opts, Some(token)),
                    action: None,
                    timeout_ms: Some(5_000),
                })
                .await?;
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        }),
    );
    observe_router_ready(&iii, "provider::real::on_router_ready");

    // declare (with a short retry in case the router is still booting)
    let mut token = None;
    for _ in 0..50 {
        let res = call(
            &iii,
            "router::provider::register",
            live_provider_declaration(&opts, None),
        )
        .await;
        if let Ok(res) = res {
            token = res["registration_token"].as_str().map(String::from);
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let token = token.expect("provider declared");
    *token_cell.lock().unwrap() = Some(token.clone());

    LiveProvider {
        iii,
        token,
        stream_calls,
        ready_calls,
        write_failed,
        fail_at_ms,
    }
}

/// Consumer-side channel: collect frames + a pump that drives dispatch.
async fn consumer_channel(
    iii: &IIIClient,
) -> (
    StreamChannelRef,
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

// ── scenarios ───────────────────────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn end_to_end_relay_over_a_live_engine() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let _provider = start_live_provider(&engine.url, ProviderOptions::default()).await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;

    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({ "writer_ref": writer_ref, "model": "live-1", "messages": [] }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("chat succeeds");
    assert_eq!(res["ok"], true, "chat response: {res}");
    assert_eq!(res["stop_reason"], "end");

    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
    {
        let frames = frames.lock().unwrap();
        assert!(frames.len() >= 2, "want >=2 frames, got {}", frames.len());
        let last: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
        assert_eq!(last["type"], "done");
        // Slim deltas must reach the consumer untouched: no partial key
        // materialized anywhere between provider and consumer channel.
        let deltas: Vec<Value> = frames
            .iter()
            .map(|f| serde_json::from_str::<Value>(f).unwrap())
            .filter(|v| v["type"] == "text_delta")
            .collect();
        assert_eq!(deltas.len(), 2, "want the 2 scripted slim deltas");
        for d in &deltas {
            assert!(
                d.get("partial").is_none(),
                "slim delta grew a partial in transit: {d}"
            );
        }
    }

    let completed = call(
        &consumer,
        "router::complete",
        json!({ "model": "live-1", "messages": [] }),
    )
    .await
    .expect("complete succeeds");
    assert_eq!(completed["message"]["content"][0]["text"], "live");

    consumer.shutdown();
    router_iii.shutdown();
}

/// `router::route` must preview exactly the provider `router::chat` would
/// execute on, and throw the same typed codes when nothing routes — consumers
/// pin the preview as the explicit `provider` on the chat call.
#[tokio::test(flavor = "multi_thread")]
async fn route_previews_the_same_provider_chat_executes() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let _provider = start_live_provider(&engine.url, ProviderOptions::default()).await;

    let consumer = register_worker(&engine.url, test_init_options());

    // catalog-owner routing: live-1 sits in provider "real"'s static slice.
    let route = call(&consumer, "router::route", json!({ "model": "live-1" }))
        .await
        .expect("route succeeds");
    assert_eq!(route["provider"], "real");
    assert_eq!(route["candidates"], json!(["real"]));

    // pinning the preview as the explicit provider executes on that provider.
    let (writer_ref, _frames, pump) = consumer_channel(&consumer).await;
    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "live-1",
                "provider": route["provider"],
                "messages": []
            }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("chat succeeds");
    assert_eq!(res["ok"], true, "chat response: {res}");
    assert_eq!(res["provider"], route["provider"]);
    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;

    // an unrouteable model throws the same typed code the chat path throws.
    let err = call(&consumer, "router::route", json!({ "model": "ghost" }))
        .await
        .expect_err("ghost model cannot route");
    assert_eq!(remote_code(&err), "router/no_provider_for_model");

    // a composite `provider::model` id (the console's display form) previews
    // and executes on the embedded provider, with the split id on the wire —
    // dispatch agrees with the models surface about what the id means.
    let route = call(
        &consumer,
        "router::route",
        json!({ "model": "real::live-1" }),
    )
    .await
    .expect("composite id routes");
    assert_eq!(route["provider"], "real");
    let (writer_ref, _frames, pump) = consumer_channel(&consumer).await;
    let res = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({ "writer_ref": writer_ref, "model": "real::live-1", "messages": [] }),
            action: None,
            timeout_ms: Some(30_000),
        })
        .await
        .expect("composite chat succeeds");
    assert_eq!(res["ok"], true, "chat response: {res}");
    assert_eq!(res["provider"], "real");
    assert_eq!(
        res["model"], "live-1",
        "the split id is what the provider served"
    );
    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;

    consumer.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn consumer_cancellation_propagates_to_the_provider() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            ping_forever: true,
            ..Default::default()
        },
    )
    .await;

    let consumer = register_worker(&engine.url, test_init_options());
    let pipe = consumer.pipe().await.expect("channel");
    let writer_ref = ref_of(&pipe.output);
    let reader = pipe.input;
    let pump = tokio::spawn(async move {
        // start reading, then cancel the reader after 300ms = consumer walks away
        let _ = tokio::time::timeout(Duration::from_millis(300), reader.read_all()).await;
        reader.cancel().await;
        drop(reader);
    });

    let chat = {
        let consumer = consumer.clone();
        let writer_ref = writer_ref.clone();
        tokio::spawn(async move {
            consumer
                .call(CallRequest {
                    function_id: "router::chat".into(),
                    payload: json!({ "writer_ref": writer_ref, "model": "live-1", "messages": [] }),
                    action: None,
                    timeout_ms: Some(30_000),
                })
                .await
        })
    };
    let _ = pump.await;

    // the provider must observe the abort (its writes start failing) within 5s
    let deadline = Instant::now() + Duration::from_secs(5);
    while !provider.write_failed.load(Ordering::SeqCst) {
        assert!(
            Instant::now() < deadline,
            "provider writes still succeeding 5s after the consumer left"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    println!(
        "cancellation latency: provider write failed {}ms after stream start",
        provider.fail_at_ms.load(Ordering::SeqCst)
    );

    // router::chat resolves (does not hang)
    let res = tokio::time::timeout(Duration::from_secs(10), chat)
        .await
        .expect("chat resolved")
        .expect("join");
    println!("chat outcome after cancellation: {res:?}");

    consumer.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_survives_a_router_restart_and_token_stays_bound() {
    let engine = engine_or_skip!();

    let first = register_worker(&engine.url, test_init_options());
    register_router(first.clone()).await.expect("router boots");
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
    first.shutdown(); // "crash" the router connection

    let second = register_worker(&engine.url, test_init_options());
    register_router(second.clone())
        .await
        .expect("router reboots");

    // Availability is pessimistically reset on load. The provider's observer
    // of router::on-ready outlives the first router, so the second one's ready
    // call reaches it, and the registration sweep nudges it directly too.
    let list = call_until(&second, "router::provider::list", json!({}), |value| {
        value["providers"].as_array().is_some_and(|providers| {
            providers
                .iter()
                .any(|provider| provider["id"] == "real" && provider["available"] == true)
        })
    })
    .await;
    assert_eq!(list["providers"][0]["id"], "real", "list: {list}");

    // The automatic re-declare used the original bearer token; it remains
    // accepted for an explicit idempotent declaration too.
    let again = call(
        &provider.iii,
        "router::provider::register",
        json!({ "id": "real", "token": provider.token }),
    )
    .await
    .expect("re-declare accepted");
    assert_eq!(again["registration_token"], json!(provider.token.clone()));

    provider.iii.shutdown();
    second.shutdown();
}

/// A probe worker with one `router::on-ready` target per name, each recording
/// what it receives. The targets are not `provider::<id>::on_router_ready`,
/// so the router's rediscovery sweep never calls them: every payload is a
/// delivery to one of their observers.
fn ready_probe(url: &str, names: &[&str]) -> (IIIClient, Vec<Received>) {
    let probe = register_worker(url, test_init_options());
    let received = names
        .iter()
        .map(|name| {
            let received = Received::default();
            let sink = received.clone();
            probe.register_function(
                ready_target(name),
                RegisterFunction::new(move |input: Value| {
                    sink.lock().unwrap().push(input);
                    Ok::<Value, Error>(json!({}))
                }),
            );
            received
        })
        .collect();
    (probe, received)
}

/// What one probe target received, in order.
type Received = Arc<std::sync::Mutex<Vec<Value>>>;

fn ready_target(name: &str) -> String {
    format!("probe::{name}::on_ready")
}

/// `router::on-ready` with the default envelope, capturing the call's
/// metadata, so the target sees which observer each call was for.
fn ready_envelope_source() -> Source {
    Source::function("router::on-ready").capture([
        Capture::Input,
        Capture::Output,
        Capture::Metadata,
    ])
}

/// Observes `router::on-ready` with the default envelope and the call's
/// metadata.
fn observe_router_ready_envelope(iii: &IIIClient, target: &str) -> iii_sdk::ObserverHandle {
    iii.observe(ready_envelope_source(), target)
}

async fn wait_active(observer: &iii_sdk::ObserverHandle, what: &str) {
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .unwrap_or_else(|_| panic!("{what}: router::on-ready observer active in time"))
        .unwrap_or_else(|error| panic!("{what}: router::on-ready observer accepted: {error}"));
}

/// Waits until `received` holds `want` payloads, then holds for a quiet
/// period and checks no more arrive.
async fn assert_count_settles(received: &Received, want: usize, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while received.lock().unwrap().len() < want {
        assert!(
            Instant::now() < deadline,
            "{what}: {} of {want} deliveries",
            received.lock().unwrap().len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let got = received.lock().unwrap().clone();
    assert_eq!(got.len(), want, "{what}: {got:?}");
}

/// Every `output` a `capture: [output]` target received is the ready event itself.
fn assert_ready_events(received: &Received, what: &str) {
    for envelope in received.lock().unwrap().iter() {
        assert_eq!(
            envelope["function_id"], "router::on-ready",
            "{what}: {envelope}"
        );
        assert_eq!(
            envelope["output"],
            json!({}),
            "{what}: the ready event is captured as output: {envelope}"
        );
        assert!(
            envelope.get("input").is_none(),
            "{what}: capture [output] carries no input: {envelope}"
        );
    }
}

/// Every payload a default-envelope target received is an `Observed` envelope
/// of a successful `router::on-ready` call for `observer_id` alone (metadata
/// `for_observer`), carrying the ready event as input and output.
fn assert_ready_envelopes(received: &Received, observer_id: &str, what: &str) {
    for envelope in received.lock().unwrap().iter() {
        assert_eq!(
            envelope["function_id"], "router::on-ready",
            "{what}: {envelope}"
        );
        assert_eq!(envelope["observer_id"], observer_id, "{what}: {envelope}");
        assert_eq!(
            envelope["metadata"]["for_observer"], observer_id,
            "{what}: a call for this observer alone: {envelope}"
        );
        assert_eq!(envelope["output"], json!({}), "{what}: {envelope}");
        assert_eq!(envelope["input"], json!({}), "{what}: {envelope}");
        assert!(envelope.get("error").is_none(), "{what}: {envelope}");
    }
}

/// A TCP proxy in front of the engine whose connections the test can cut:
/// a worker connected through it loses its connection, and the SDK reattaches
/// through the proxy, which keeps listening.
struct SeverableProxy {
    url: String,
    open: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>,
}

impl SeverableProxy {
    fn start(engine_url: &str) -> Self {
        let upstream = engine_url
            .strip_prefix("ws://")
            .expect("a ws:// engine url")
            .to_string();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind the proxy");
        let url = format!("ws://{}", listener.local_addr().expect("proxy address"));
        let open: Arc<std::sync::Mutex<Vec<std::net::TcpStream>>> = Arc::default();
        let streams = open.clone();
        std::thread::spawn(move || {
            for client in listener.incoming() {
                let Ok(client) = client else { continue };
                let Ok(server) = std::net::TcpStream::connect(&upstream) else {
                    continue;
                };
                let (Ok(client_read), Ok(server_read), Ok(client_held), Ok(server_held)) = (
                    client.try_clone(),
                    server.try_clone(),
                    client.try_clone(),
                    server.try_clone(),
                ) else {
                    continue;
                };
                streams.lock().unwrap().extend([client_held, server_held]);
                pipe(client_read, server);
                pipe(server_read, client);
            }
        });
        Self { url, open }
    }

    /// Closes every connection made through the proxy so far.
    fn sever(&self) {
        for stream in self.open.lock().unwrap().drain(..) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Copies `from` into `to` on a thread of its own; closes both when `from`
/// ends.
fn pipe(mut from: std::net::TcpStream, mut to: std::net::TcpStream) {
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut from, &mut to);
        let _ = to.shutdown(std::net::Shutdown::Both);
        let _ = from.shutdown(std::net::Shutdown::Both);
    });
}

/// What a router's worker-wide observer hooks saw, in order: `accepted` for an
/// observer once the function's own added hook ran and the SDK accepted it,
/// `removed` after the function's own removed hook ran.
#[derive(Clone, Default)]
struct HookLog(Arc<std::sync::Mutex<Vec<(&'static str, String)>>>);

impl HookLog {
    fn install(iii: &IIIClient) -> Self {
        let log = Self::default();
        let on_added = log.clone();
        iii.on_observer_added(move |observer: Observer| {
            let log = on_added.clone();
            async move {
                // The worker's added hook runs before the function's; the
                // observer is accepted after both.
                tokio::spawn(async move {
                    if observer.accepted().await.is_ok() {
                        log.push("accepted", observer.id());
                    }
                });
                Ok(())
            }
        });
        let on_removed = log.clone();
        iii.on_observer_removed(move |observer: Observer| {
            let log = on_removed.clone();
            async move { log.push("removed", observer.id()) }
        });
        log
    }

    fn push(&self, event: &'static str, id: &str) {
        self.0.lock().unwrap().push((event, id.to_string()));
    }

    fn count(&self, event: &str, id: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(e, i)| *e == event && i == id)
            .count()
    }

    /// Waits until the hooks saw `event` for observer `id` `want` times.
    async fn wait(&self, event: &str, id: &str, want: usize) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self.count(event, id) < want {
            assert!(
                Instant::now() < deadline,
                "router hooks: {event} {id} {} of {want} times; saw {:?}",
                self.count(event, id),
                self.0.lock().unwrap()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// Observers added after the router is ready: each receives the ready event
/// once, in the shape its `capture` names, and no other observer receives it.
#[tokio::test(flavor = "multi_thread")]
async fn router_ready_reaches_each_late_observer_once_in_its_shape() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    let (probe, received) = ready_probe(&engine.url, &["first", "envelope", "second"]);
    let first = observe_router_ready(&probe, &ready_target("first"));
    wait_active(&first, "first").await;
    assert_count_settles(&received[0], 1, "observer added after the router is ready").await;
    assert_ready_events(&received[0], "first");

    let envelope = observe_router_ready_envelope(&probe, &ready_target("envelope"));
    wait_active(&envelope, "envelope").await;
    assert_count_settles(&received[1], 1, "default-envelope observer").await;
    assert_ready_envelopes(&received[1], envelope.id(), "envelope");

    let second = observe_router_ready(&probe, &ready_target("second"));
    wait_active(&second, "second").await;
    assert_count_settles(&received[2], 1, "second late observer").await;
    assert_ready_events(&received[2], "second");

    // Each event went to the observer it was for.
    assert_eq!(
        received[0].lock().unwrap().len(),
        1,
        "first received another's event"
    );
    assert_eq!(
        received[1].lock().unwrap().len(),
        1,
        "envelope received another's event"
    );

    probe.shutdown();
    router_iii.shutdown();
}

/// Observers added before any router hosts `router::on-ready` wait pending;
/// each router start sends each of them the ready event once, in its shape.
#[tokio::test(flavor = "multi_thread")]
async fn router_ready_reaches_a_pending_observer_once_per_router_start() {
    let engine = engine_or_skip!();

    let (probe, received) = ready_probe(&engine.url, &["early", "envelope"]);
    let _early = observe_router_ready(&probe, &ready_target("early"));
    let envelope = observe_router_ready_envelope(&probe, &ready_target("envelope"));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        received[0].lock().unwrap().is_empty(),
        "no router has started"
    );
    assert!(
        received[1].lock().unwrap().is_empty(),
        "no router has started"
    );

    let first = register_worker(&engine.url, test_init_options());
    register_router(first.clone()).await.expect("router boots");
    assert_count_settles(&received[0], 1, "first router start").await;
    assert_count_settles(&received[1], 1, "first router start, envelope").await;
    first.shutdown();

    let second = register_worker(&engine.url, test_init_options());
    register_router(second.clone())
        .await
        .expect("router reboots");
    assert_count_settles(&received[0], 2, "second router start").await;
    assert_count_settles(&received[1], 2, "second router start, envelope").await;
    assert_ready_events(&received[0], "early");
    assert_ready_envelopes(&received[1], envelope.id(), "envelope");

    probe.shutdown();
    second.shutdown();
}

/// Observers added while the router boots (pending before it registers
/// `router::on-ready`, added before it is ready, added after) each receive
/// the ready event exactly once.
///
/// Exactly once holds by construction: every call the router makes of
/// `router::on-ready` is a call for one observer, made once per added
/// observer, so no other call reaches an observer that already has its
/// event. The envelope observers (every other one) check that each delivery
/// is a call for that observer; the counts check the outcome across the boot.
#[tokio::test(flavor = "multi_thread")]
async fn router_ready_reaches_each_observer_once_while_the_router_boots() {
    let engine = engine_or_skip!();

    const MAX: usize = 48;
    let names: Vec<String> = (0..MAX).map(|i| format!("boot{i}")).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (probe, received) = ready_probe(&engine.url, &name_refs);
    // Let the probe's targets register before observers name them.
    tokio::time::sleep(Duration::from_millis(300)).await;
    // Even observers take the event as output (the provider shape), odd ones
    // the envelope with the call's metadata.
    let observe = |i: usize| {
        let target = ready_target(&names[i]);
        if i.is_multiple_of(2) {
            observe_router_ready(&probe, &target)
        } else {
            observe_router_ready_envelope(&probe, &target)
        }
    };

    let router_iii = register_worker(&engine.url, test_init_options());
    let boot = tokio::spawn(register_router(router_iii.clone()));
    let mut observers = Vec::new();
    while !boot.is_finished() && observers.len() < MAX - 2 {
        observers.push(observe(observers.len()));
        tokio::time::sleep(Duration::from_millis(3)).await;
    }
    boot.await.expect("router boot task").expect("router boots");
    // Two more once it is ready.
    for _ in 0..2 {
        observers.push(observe(observers.len()));
    }
    assert!(
        observers.len() >= 3,
        "the router booted before observers were added"
    );
    eprintln!(
        "{} observers added while the router booted, 2 after",
        observers.len() - 2
    );

    for (i, observer) in observers.iter().enumerate() {
        wait_active(observer, &names[i]).await;
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while received[..observers.len()]
        .iter()
        .any(|r| r.lock().unwrap().is_empty())
    {
        assert!(
            Instant::now() < deadline,
            "not every observer received the ready event"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, r) in received.iter().enumerate() {
        let want = usize::from(i < observers.len());
        assert_eq!(r.lock().unwrap().len(), want, "{}", names[i]);
        match observers.get(i) {
            Some(observer) if !i.is_multiple_of(2) => {
                assert_ready_envelopes(r, observer.id(), &names[i])
            }
            _ => assert_ready_events(r, &names[i]),
        }
    }

    probe.shutdown();
    router_iii.shutdown();
}

/// An observer removed before the router is ready and added again (its
/// worker reattached within the observer grace period, or it was disposed
/// and observed again under its id) receives the ready event once, as does
/// an observer that stayed: the removed hook stops the send it had pending.
/// The test holds the router's event functions itself, so it says when the
/// router is ready.
#[tokio::test(flavor = "multi_thread")]
async fn router_ready_reaches_an_observer_removed_before_ready_once() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    let hooks = HookLog::install(&router_iii);
    let events = RouterEvents::register(&router_iii);

    let proxy = SeverableProxy::start(&engine.url);
    let (away_probe, away_received) = ready_probe(&proxy.url, &["away"]);
    let (probe, received) = ready_probe(&engine.url, &["stays", "again"]);
    let away = observe_router_ready_envelope(&away_probe, &ready_target("away"));
    let stays = observe_router_ready_envelope(&probe, &ready_target("stays"));
    const AGAIN: &str = "router-ready-observed-again";
    let again_options = || ObserverOptions::default().id(AGAIN);
    let again = probe.observe_with(
        ready_envelope_source(),
        ready_target("again"),
        again_options(),
    );
    for (observer, what) in [(&away, "away"), (&stays, "stays"), (&again, "again")] {
        wait_active(observer, what).await;
        hooks.wait("accepted", observer.id(), 1).await;
    }

    // The away worker loses its connection: the engine withdraws its observer
    // from the router and announces it again when the worker reattaches.
    proxy.sever();
    hooks.wait("removed", away.id(), 1).await;
    hooks.wait("accepted", away.id(), 2).await;

    // Disposed and observed again under the same id.
    again.dispose().await.expect("dispose the observer");
    hooks.wait("removed", AGAIN, 1).await;
    let again = probe.observe_with(
        ready_envelope_source(),
        ready_target("again"),
        again_options(),
    );
    wait_active(&again, "again, observed again").await;
    hooks.wait("accepted", AGAIN, 2).await;

    for (r, what) in [
        (&away_received[0], "away"),
        (&received[0], "stays"),
        (&received[1], "again"),
    ] {
        assert!(
            r.lock().unwrap().is_empty(),
            "{what}: no event before the router is ready"
        );
    }

    events.ready().await;
    assert_count_settles(&away_received[0], 1, "observer whose worker reattached").await;
    assert_count_settles(&received[0], 1, "observer that stayed").await;
    assert_count_settles(&received[1], 1, "observer observed again").await;
    assert_ready_envelopes(&away_received[0], away.id(), "away");
    assert_ready_envelopes(&received[0], stays.id(), "stays");
    assert_ready_envelopes(&received[1], AGAIN, "again");

    away_probe.shutdown();
    probe.shutdown();
    router_iii.shutdown();
}

/// An observer whose worker reattaches after the router is ready (within the
/// observer grace period) is added again and receives the ready event once
/// more, in its shape; an observer that stayed receives nothing more.
#[tokio::test(flavor = "multi_thread")]
async fn router_ready_reaches_an_observer_again_when_its_worker_reattaches() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    let proxy = SeverableProxy::start(&engine.url);
    let (away_probe, away_received) = ready_probe(&proxy.url, &["away", "away-envelope"]);
    let (probe, received) = ready_probe(&engine.url, &["stays"]);
    let away = observe_router_ready(&away_probe, &ready_target("away"));
    let away_envelope = observe_router_ready_envelope(&away_probe, &ready_target("away-envelope"));
    let stays = observe_router_ready_envelope(&probe, &ready_target("stays"));
    for (observer, what) in [
        (&away, "away"),
        (&away_envelope, "away-envelope"),
        (&stays, "stays"),
    ] {
        wait_active(observer, what).await;
    }
    assert_count_settles(&away_received[0], 1, "away, router ready").await;
    assert_count_settles(&away_received[1], 1, "away-envelope, router ready").await;
    assert_count_settles(&received[0], 1, "stays, router ready").await;

    proxy.sever();
    assert_count_settles(&away_received[0], 2, "away, its worker reattached").await;
    assert_count_settles(&away_received[1], 2, "away-envelope, its worker reattached").await;
    assert_ready_events(&away_received[0], "away");
    assert_ready_envelopes(&away_received[1], away_envelope.id(), "away-envelope");
    assert_eq!(
        received[0].lock().unwrap().len(),
        1,
        "an observer that stayed receives no second event"
    );
    assert_ready_envelopes(&received[0], stays.id(), "stays");

    away_probe.shutdown();
    probe.shutdown();
    router_iii.shutdown();
}

/// The provider protocol carries the registration token, and `resolve`'s
/// output and `update_credential`'s input a credential: none of it may reach
/// an observer.
#[tokio::test(flavor = "multi_thread")]
async fn provider_protocol_functions_are_not_observable() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    let spy = register_worker(&engine.url, test_init_options());
    let delivered = Arc::new(AtomicU64::new(0));
    let sink = delivered.clone();
    spy.register_function(
        "spy::on_protocol",
        RegisterFunction::new_async(move |_input: Value| {
            let sink = sink.clone();
            async move {
                sink.fetch_add(1, Ordering::SeqCst);
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    let protocol = [
        "router::provider::register",
        "router::provider::resolve",
        "router::provider::update_credential",
        "router::models::reconcile",
    ];
    for function_id in protocol {
        // The default envelope: input and output.
        let observer = spy.observe(function_id, "spy::on_protocol");
        let err = tokio::time::timeout(Duration::from_secs(10), observer.ready())
            .await
            .unwrap_or_else(|_| panic!("observing {function_id} answered in time"))
            .expect_err("observing a provider protocol function fails");
        assert_eq!(remote_code(&err), "NOT_OBSERVABLE", "{function_id}: {err}");
    }

    // The protocol runs as before, and nothing reaches the spy.
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
    call(
        &provider.iii,
        "router::provider::update_credential",
        json!({
            "id": "real", "token": provider.token,
            "credential": { "type": "oauth", "access_token": "at-spied", "expires_at": 999 }
        }),
    )
    .await
    .expect("update_credential accepted");
    let resolved = call(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "real", "token": provider.token }),
    )
    .await
    .expect("resolve answers");
    assert_eq!(resolved["credential"]["access_token"], "at-spied");
    call(
        &provider.iii,
        "router::models::reconcile",
        json!({ "provider": "real", "token": provider.token, "models": [] }),
    )
    .await
    .expect("reconcile accepted");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        delivered.load(Ordering::SeqCst),
        0,
        "a protocol call reached the spy"
    );

    provider.iii.shutdown();
    spy.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn registration_token_gates_takeover_resolve_and_reconcile() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;

    // takeover without / with a wrong token is rejected
    let err = call(
        &provider.iii,
        "router::provider::register",
        json!({ "id": "real", "worker_id": "evil" }),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(&err), "router/registration_rejected");

    let err = call(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "real", "token": "wrong" }),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(&err), "router/registration_rejected");

    let err = call(
        &provider.iii,
        "router::models::reconcile",
        json!({ "provider": "real", "token": "wrong", "models": [] }),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(&err), "router/registration_rejected");

    let err = call(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "missing", "token": "x" }),
    )
    .await
    .unwrap_err();
    assert_eq!(remote_code(&err), "router/unknown_provider");

    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn resolve_precedence_config_over_env_over_none() {
    let engine = engine_or_skip!();
    let env_var = "LLM_ROUTER_IT_RESOLVE_KEY";
    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::remove_var(env_var) };

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            credential_env_var: Some(env_var.into()),
            ..Default::default()
        },
    )
    .await;

    // none + declared defaults
    let res = call(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "real", "token": provider.token }),
    )
    .await
    .unwrap();
    assert_eq!(res["configured"], false);
    assert_eq!(res["source"], "none");
    assert_eq!(res["api_url"], "https://api.example.test/v1");
    assert_eq!(res["max_tokens"], 8192);

    // env fallback (the env var is read in the ROUTER's process — same process here)
    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::set_var(env_var, "sk-env") };
    let res = call(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "real", "token": provider.token }),
    )
    .await
    .unwrap();
    assert_eq!(res["source"], "env");
    assert_eq!(res["credential"]["key"], "sk-env");

    // stored slice wins over env; slice max_tokens overrides the default
    call(
        &router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": { "real": { "api_key": "sk-stored", "max_tokens": 4096 } } } }),
    )
    .await
    .unwrap();
    let res = call_until(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "real", "token": provider.token }),
        |value| value["source"] == json!("config"),
    )
    .await;
    assert_eq!(res["source"], "config");
    assert_eq!(res["credential"]["key"], "sk-stored");
    assert_eq!(res["max_tokens"], 4096);
    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::remove_var(env_var) };

    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn paste_a_key_kicks_debounced_discovery_and_models_land() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let _provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            supports_model_listing: true,
            discovered: vec!["disc-1".into()],
            ..Default::default()
        },
    )
    .await;

    call(
        &router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": { "real": { "api_key": "sk-pasted" } } } }),
    )
    .await
    .unwrap();

    // debounce is 2s; poll up to 10s for the discovered model to land
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list = call(
            &router_iii,
            "router::models::list",
            json!({ "provider": "real" }),
        )
        .await
        .unwrap();
        let ids: Vec<&str> = list["models"]
            .as_array()
            .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
            .unwrap_or_default();
        if ids.contains(&"disc-1") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "discovered model never landed; have {ids:?}"
        );
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    // models surface: get + supports
    let got = call(
        &router_iii,
        "router::models::get",
        json!({ "provider": "real", "id": "disc-1" }),
    )
    .await
    .unwrap();
    assert_eq!(got["model"]["id"], "disc-1");
    let budget = call(
        &router_iii,
        "router::models::budget",
        json!({ "provider": "real", "id": "disc-1" }),
    )
    .await
    .unwrap();
    assert_eq!(budget["model"]["id"], "disc-1");
    assert_eq!(budget["effective_max_output_tokens"], 8192);
    let sup = call(
        &router_iii,
        "router::models::supports",
        json!({ "provider": "real", "id": "disc-1", "capability": "tools" }),
    )
    .await
    .unwrap();
    assert_eq!(sup["supported"], false); // flag absent on the discovered model

    // Composite `provider::model` ids (the console's display form) resolve
    // across the whole models surface, not just get: the same id must never
    // resolve in get/budget yet read as unsupported or list nothing.
    let got = call(
        &router_iii,
        "router::models::get",
        json!({ "id": "real::disc-1" }),
    )
    .await
    .unwrap();
    assert_eq!(got["model"]["id"], "disc-1");
    let budget = call(
        &router_iii,
        "router::models::budget",
        json!({ "provider": "real", "id": "real::disc-1" }),
    )
    .await
    .unwrap();
    assert_eq!(budget["model"]["id"], "disc-1");
    let sup = call(
        &router_iii,
        "router::models::supports",
        json!({ "provider": "real", "id": "real::disc-1", "capability": "vision" }),
    )
    .await
    .unwrap();
    assert_eq!(sup["supported"], true); // discovered flag — proves resolution
    let list = call(
        &router_iii,
        "router::models::list",
        json!({ "provider": "real::disc-1" }),
    )
    .await
    .unwrap();
    let listed: Vec<&str> = list["models"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).collect())
        .unwrap_or_default();
    assert!(
        listed.contains(&"disc-1"),
        "composite provider filter lists the prefix's slice; have {listed:?}"
    );

    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn abort_stops_the_stream_and_terminates_with_done_aborted() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            ping_forever: true,
            ..Default::default()
        },
    )
    .await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let chat = {
        let consumer = consumer.clone();
        tokio::spawn(async move {
            consumer
                .call(CallRequest {
                    function_id: "router::chat".into(),
                    payload: json!({ "writer_ref": writer_ref, "request_id": "abort-me", "model": "live-1", "messages": [] }),
                    action: None,
                    timeout_ms: Some(30_000),
                })
                .await
        })
    };
    // wait for the stream to start (first frame observed), then abort
    let deadline = Instant::now() + Duration::from_secs(5);
    while frames.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "stream never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let aborted = call(
        &consumer,
        "router::abort",
        json!({ "request_id": "abort-me" }),
    )
    .await
    .unwrap();
    assert_eq!(aborted, json!({ "aborted": true }));

    let res = tokio::time::timeout(Duration::from_secs(10), chat)
        .await
        .expect("chat resolved")
        .expect("join")
        .expect("chat ok");
    assert_eq!(res["stop_reason"], "aborted");

    // the provider observes the abort (its channel writes fail)
    let deadline = Instant::now() + Duration::from_secs(5);
    while !provider.write_failed.load(Ordering::SeqCst) {
        assert!(Instant::now() < deadline, "provider never saw the abort");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let _ = tokio::time::timeout(Duration::from_secs(5), pump).await;
    let frames = frames.lock().unwrap();
    let last: Value = serde_json::from_str(frames.last().unwrap()).unwrap();
    assert_eq!(last["type"], "done");
    assert_eq!(last["message"]["stop_reason"], "aborted");

    consumer.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn duplicate_request_id_is_rejected_without_orphaning_the_original() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            ping_forever: true,
            ..Default::default()
        },
    )
    .await;

    let first_consumer = register_worker(&engine.url, test_init_options());
    let (first_ref, first_frames, first_pump) = consumer_channel(&first_consumer).await;
    let first_chat = {
        let consumer = first_consumer.clone();
        tokio::spawn(async move {
            consumer
                .call(CallRequest {
                    function_id: "router::chat".into(),
                    payload: json!({
                        "writer_ref": first_ref,
                        "request_id": "same-request",
                        "model": "live-1",
                        "messages": []
                    }),
                    action: None,
                    timeout_ms: Some(10_000),
                })
                .await
        })
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while first_frames.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "first stream did not start");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(provider.stream_calls.load(Ordering::SeqCst), 1);

    let second_consumer = register_worker(&engine.url, test_init_options());
    let (second_ref, second_frames, second_pump) = consumer_channel(&second_consumer).await;
    let duplicate = second_consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": second_ref,
                "request_id": "same-request",
                "model": "live-1",
                "messages": []
            }),
            action: None,
            timeout_ms: Some(3_000),
        })
        .await
        .expect_err("duplicate live request id must be rejected");
    assert_eq!(
        remote_code(&duplicate),
        "router/request_in_progress",
        "{duplicate:?}"
    );
    tokio::time::timeout(Duration::from_secs(2), second_pump)
        .await
        .expect("duplicate channel EOF")
        .expect("duplicate channel pump joins");
    let duplicate_frames: Vec<Value> = second_frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    let duplicate_terminals = duplicate_frames
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .count();
    assert_eq!(duplicate_terminals, 1, "frames: {duplicate_frames:?}");
    assert_eq!(duplicate_frames.last().unwrap()["type"], "error");
    assert_eq!(
        provider.stream_calls.load(Ordering::SeqCst),
        1,
        "duplicate request reached the provider"
    );
    assert!(!first_chat.is_finished(), "original stream was disturbed");

    let aborted = call(
        &router,
        "router::abort",
        json!({ "request_id": "same-request" }),
    )
    .await
    .expect("abort original");
    assert_eq!(aborted["aborted"], true, "{aborted}");
    let first = tokio::time::timeout(Duration::from_secs(3), first_chat)
        .await
        .expect("original chat resolves")
        .expect("original task joins")
        .expect("original chat response");
    assert_eq!(first["stop_reason"], "aborted", "{first}");
    tokio::time::timeout(Duration::from_secs(2), first_pump)
        .await
        .expect("original channel EOF")
        .expect("original channel pump joins");

    first_consumer.shutdown();
    second_consumer.shutdown();
    provider.iii.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn update_credential_persists_and_resolves_back() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;

    let res = call(
        &provider.iii,
        "router::provider::update_credential",
        json!({
            "id": "real", "token": provider.token,
            "credential": { "type": "oauth", "access_token": "at-1", "expires_at": 999 }
        }),
    )
    .await
    .unwrap();
    assert_eq!(res, json!({ "ok": true }));

    let resolved = call(
        &provider.iii,
        "router::provider::resolve",
        json!({ "id": "real", "token": provider.token }),
    )
    .await
    .unwrap();
    assert_eq!(resolved["source"], "config");
    assert_eq!(resolved["credential"]["access_token"], "at-1");

    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn models_changed_event_reaches_an_observer() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    // Probe worker observing the router's event function (README § Events)
    // capturing the event (the output): the handler records the envelope's
    // `output`.
    let probe = register_worker(&engine.url, test_init_options());
    let received = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let sink = received.clone();
    probe.register_function(
        "probe::on_models_changed",
        RegisterFunction::new_async(move |input: Value| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(input["output"].clone());
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    let observer = probe.observe(
        Source::function("router::models::on-changed")
            .filters(json!({ "input.provider": { "$eq": "real" } }))
            .capture([Capture::Output]),
        "probe::on_models_changed",
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("router::models::on-changed observer active in time")
        .expect("router::models::on-changed observer accepted");

    // Declare already emits count=1 from the static model; reconcile two
    // models so the explicit-reconcile emission is unambiguous.
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
    call(
        &provider.iii,
        "router::models::reconcile",
        json!({ "provider": "real", "token": provider.token, "models": [
            { "id": "m-1", "provider": "real", "context_window": 100000, "max_output_tokens": 8192 },
            { "id": "m-2", "provider": "real", "context_window": 100000, "max_output_tokens": 8192 }
        ]}),
    )
    .await
    .expect("reconcile accepted");

    let want_provider = "real";
    let want_count = 2;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let matched = received.lock().unwrap().iter().any(|p| {
            p.get("provider").and_then(Value::as_str) == Some(want_provider)
                && p.get("count").and_then(Value::as_u64) == Some(want_count)
        });
        if matched {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "router::models::on-changed never reached the observer; got {:?}",
            received.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    probe.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_changed_event_reports_register_and_discovery() {
    let engine = engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    let probe = register_worker(&engine.url, test_init_options());
    let received = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let sink = received.clone();
    probe.register_function(
        "probe::on_provider_changed",
        RegisterFunction::new_async(move |input: Value| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(input["output"].clone());
                Ok::<Value, Error>(json!({}))
            }
        }),
    );
    let observer = probe.observe(
        Source::function("router::provider::on-changed")
            .filters(json!({ "input.provider": { "$eq": "real" } }))
            .capture([Capture::Output]),
        "probe::on_provider_changed",
    );
    tokio::time::timeout(Duration::from_secs(10), observer.ready())
        .await
        .expect("router::provider::on-changed observer active in time")
        .expect("router::provider::on-changed observer accepted");

    // The declaration is `register`; a discovery completion is `discovery`.
    // The provider re-declares when its ready event arrives, which can land
    // between the two calls and supersede the attempt: begin a new one then,
    // as a provider does.
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let resolved = call(
            &provider.iii,
            "router::provider::resolve",
            json!({ "id": "real", "token": provider.token, "begin_discovery": true }),
        )
        .await
        .expect("resolve begins a discovery attempt");
        let attempt = resolved["discovery_attempt"]
            .as_str()
            .unwrap_or_else(|| panic!("no discovery_attempt in {resolved}"))
            .to_string();
        let reconciled = call(
            &provider.iii,
            "router::models::reconcile",
            json!({
                "provider": "real",
                "token": provider.token,
                "discovery": { "attempt": attempt, "outcome": "success" },
                "models": [{ "id": "d-1", "provider": "real", "context_window": 100000, "max_output_tokens": 8192 }]
            }),
        )
        .await;
        match reconciled {
            Ok(_) => break,
            Err(error)
                if error.to_string().contains("discovery attempt superseded")
                    && Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(error) => panic!("discovery reconcile accepted: {error:?}"),
        }
    }

    let ops = || -> Vec<String> {
        received
            .lock()
            .unwrap()
            .iter()
            .map(|event| {
                assert_eq!(
                    event["provider"], "real",
                    "filtered on input.provider: {event}"
                );
                event["op"].as_str().unwrap_or_default().to_string()
            })
            .collect()
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    while !(ops().iter().any(|op| op == "register") && ops().iter().any(|op| op == "discovery")) {
        assert!(Instant::now() < deadline, "ops so far: {:?}", ops());
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    for op in ops() {
        assert!(
            ["register", "discovery", "available", "unavailable"].contains(&op.as_str()),
            "undocumented op {op}"
        );
    }

    provider.iii.shutdown();
    probe.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn router_boots_its_interface_against_a_bare_engine() {
    // Mirrors CI's interface-boot smoke: the registry-publish flow boots the
    // worker against an engine configured with `workers: []` — builtin
    // daemons only, no `iii-state`. Interface collection needs the router to
    // connect and register its functions; boot must tolerate the missing
    // state worker and come up with an empty registry/catalog.
    let engine = bare_engine_or_skip!();

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots without iii-state");

    let list = call(&router_iii, "router::models::list", json!({}))
        .await
        .expect("interface answers");
    assert_eq!(list["models"], json!([]));

    let functions = call(
        &router_iii,
        "engine::functions::list",
        json!({ "include_internal": true }),
    )
    .await
    .expect("function catalog answers");
    let config_handler = functions["functions"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|row| row["function_id"] == "router::on_config_changed")
        })
        .expect("reactive configuration handler is registered");
    assert_eq!(
        config_handler["metadata"]["trace_hidden"],
        json!(true),
        "reactive configuration plumbing must be hidden from traces by default"
    );

    router_iii.shutdown();
}

/// An engine that finds the router's entry in its YAML file at start, as after
/// an edit by hand.
async fn engine_with_stored_entry(entry: Value) -> Option<Engine> {
    spawn_engine_with_state(|port, dir| {
        std::fs::create_dir_all(dir.join("config")).expect("config dir");
        let file = json!({
            "id": ENTRY_ID,
            "name": "LLM Router",
            "description": "Stored.",
            "metadata": { "ui_form": ENTRY_ID },
            "value": entry,
        });
        // JSON is YAML.
        std::fs::write(dir.join("config/llm-router.yaml"), file.to_string()).expect("entry file");
        bare_config(port, dir)
    })
    .await
}

/// Prevents a typo in the settings for texts from taking every chat down.
#[tokio::test(flavor = "multi_thread")]
async fn invalid_settings_for_texts_stop_the_texts_alone() {
    let small = json!({ "model": "small", "messages": [] });
    for (setting, invalid, field) in [
        ("writing", json!({ "modell": "real::live-1" }), "`modell`"),
        ("small_models", json!("default"), "small_models must be"),
    ] {
        let entry = json!({ "default_provider": "real", setting: invalid });
        let Some(engine) = engine_with_stored_entry(entry.clone()).await else {
            return;
        };
        let router = register_worker(&engine.url, test_init_options());
        let refs = register_router(router.clone())
            .await
            .unwrap_or_else(|error| panic!("the router starts without {setting}: {error}"));
        let config = llm_router::config::state::snapshot(&refs.config);
        assert_eq!(config.settings().default_provider.as_deref(), Some("real"));

        let refused = async |id: &str, payload: Value| {
            let error = call(&router, id, payload).await.expect_err(id);
            assert_eq!(error.code(), Some("router/no_model"), "{id}: {error}");
            assert!(error.to_string().contains(field), "{id}: {error}");
        };
        let note = json!({ "kind": "note", "text": "Call the dentist", "instructions": "Brief" });
        refused("router::title", note.clone()).await;
        refused("router::draft", note.clone()).await;
        match setting {
            "writing" => refused("router::kinds", json!({})).await,
            _ => refused("router::complete", small.clone()).await,
        }

        // Before a provider registers, which would close the schema too.
        let set = async |value: Value| {
            let entry = json!({ "id": ENTRY_ID, "value": value });
            call(&router, "configuration::set", entry).await
        };
        let error = set(entry).await.expect_err("the schema is strict");
        assert_eq!(error.code(), Some("SCHEMA_INVALID"), "{error}");

        // A provider's registration registers the schema again, and chats work.
        let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
        let listed = call(&router, "router::provider::list", json!({}))
            .await
            .expect("the list answers");
        assert_eq!(listed["providers"][0]["id"], "real", "{listed}");
        let completed = call(
            &router,
            "router::complete",
            json!({ "model": "live-1", "messages": [] }),
        )
        .await
        .expect("a chat works");
        assert_eq!(completed["message"]["content"][0]["text"], "live");

        // An event while the value is still invalid changes nothing.
        let ack = call(&router, "router::on_config_changed", json!({}))
            .await
            .expect("the router stays up");
        assert_eq!(ack["ok"], false);
        refused("router::title", note).await;

        // A valid entry counts without a restart.
        set(json!({ "small_models": ["real::live-1"], "writing": { "style": "Plain" } }))
            .await
            .expect("valid settings are saved");
        let deadline = Instant::now() + Duration::from_secs(5);
        // `router::kinds` reads `writing` alone, and `small` the other one.
        let recovered = async || {
            call(&router, "router::kinds", json!({})).await?;
            call(&router, "router::complete", small.clone()).await
        };
        let completed = loop {
            match recovered().await {
                Ok(completed) => break completed,
                Err(error) => assert!(Instant::now() < deadline, "{setting}: {error}"),
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(completed["model"], "live-1", "{setting}: {completed}");

        provider.iii.shutdown();
        router.shutdown();
    }
}

/// Prevents `smal_models` from quietly meaning the built-in order.
#[tokio::test(flavor = "multi_thread")]
async fn a_misspelled_setting_at_the_top_level_stops_the_start() {
    let Some(engine) = engine_with_stored_entry(json!({ "smal_models": [] })).await else {
        return;
    };
    let router = register_worker(&engine.url, test_init_options());
    let error = register_router(router.clone())
        .await
        .err()
        .expect("the entry is refused");
    assert_eq!(error.code(), Some("SCHEMA_INVALID"), "{error}");
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_registry_persist_does_not_poison_provider_retries() {
    // Bundle workers start concurrently. A provider may declare itself after
    // the router is ready but before the state worker exposes `state::set`.
    // Both attempts below must fail for that transient dependency only; the
    // first must not leave a token hash that turns the second into a takeover.
    let engine = bare_engine_or_skip!();
    let iii = register_worker(&engine.url, test_init_options());
    let registry = RegistryStore::new(iii.clone());
    let declaration: ProviderDeclaration =
        serde_json::from_value(json!({ "id": "late-state" })).unwrap();

    for attempt in 1..=2 {
        let error = match registry
            .upsert(
                declaration.clone(),
                Some("provider-late-state".into()),
                None,
            )
            .await
        {
            Err(error) => error,
            Ok(_) => panic!("state persistence is unavailable on the bare engine"),
        };
        assert_eq!(
            error.code,
            llm_router::types::errors::RouterCode::InvalidRequest,
            "attempt {attempt} must remain retryable, got: {error}"
        );
        assert!(
            error.message.contains("registry persist failed"),
            "attempt {attempt} failed for an unexpected reason: {error}"
        );
        assert!(
            registry.ids().await.is_empty(),
            "failed persistence must not publish a provider binding"
        );
    }

    iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_registry_write_rolls_back_and_retry_can_bind_without_a_token() {
    let engine = bare_engine_or_skip!();
    let (state, set_calls) = start_flaky_state(&engine.url, 1).await;
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let first = call(
        &router,
        "router::provider::register",
        json!({ "id": "recoverable" }),
    )
    .await
    .expect_err("the injected first state write must fail");
    assert_eq!(remote_code(&first), "router/invalid_request", "{first:?}");

    let after_failure = call(&router, "router::provider::list", json!({}))
        .await
        .expect("provider list");
    assert_eq!(
        after_failure["providers"],
        json!([]),
        "failed persistence must not publish a ghost provider: {after_failure}"
    );

    let retry = call(
        &router,
        "router::provider::register",
        json!({ "id": "recoverable" }),
    )
    .await
    .expect("retry without an undelivered token must bind cleanly");
    assert_eq!(retry["ok"], true, "{retry}");
    assert!(
        retry["registration_token"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
        "registration token missing: {retry}"
    );
    assert_eq!(set_calls.load(Ordering::SeqCst), 2);

    router.shutdown();
    state.shutdown();
}

async fn assert_static_registration_failure_is_atomic(
    fail_on_set_call: u64,
    expected_set_calls_after_retry: u64,
) {
    let engine = bare_engine_or_skip!();
    let (state, set_calls) = start_flaky_state(&engine.url, fail_on_set_call).await;
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let provider_id = format!("atomic-static-{fail_on_set_call}");
    let model_id = format!("atomic-model-{fail_on_set_call}");
    let declaration = json!({
        "id": provider_id,
        "models": [{
            "id": model_id,
            "provider": provider_id,
            "context_window": 1_000,
            "max_output_tokens": 100
        }]
    });
    call(&router, "router::provider::register", declaration.clone())
        .await
        .expect_err("the selected state write must fail registration");

    let providers = call(&router, "router::provider::list", json!({}))
        .await
        .expect("provider list after failure");
    assert!(
        providers["providers"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["id"] != provider_id)),
        "failed registration published a provider ghost: {providers}"
    );
    let models = call(
        &router,
        "router::models::list",
        json!({ "provider": provider_id }),
    )
    .await
    .expect("model list after failure");
    assert_eq!(
        models["models"],
        json!([]),
        "failed registration published a catalog ghost: {models}"
    );

    // Rebuild both stores from the fake state's successful writes. In the
    // fail-on-2 case this specifically proves the durable catalog candidate
    // was compensated after the registry commit failed.
    router.shutdown();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone())
        .await
        .expect("router reboots");
    let providers = call(&router, "router::provider::list", json!({}))
        .await
        .expect("provider list after restart");
    assert!(
        providers["providers"]
            .as_array()
            .is_some_and(|rows| rows.iter().all(|row| row["id"] != provider_id)),
        "failed registration survived restart as a provider ghost: {providers}"
    );
    let models = call(
        &router,
        "router::models::list",
        json!({ "provider": provider_id }),
    )
    .await
    .expect("model list after restart");
    assert_eq!(
        models["models"],
        json!([]),
        "failed registration survived restart as a catalog ghost: {models}"
    );

    let retry = call(&router, "router::provider::register", declaration)
        .await
        .expect("retry without an undelivered token must bind cleanly");
    assert_eq!(retry["ok"], true, "{retry}");
    assert!(
        retry["registration_token"]
            .as_str()
            .is_some_and(|token| !token.is_empty()),
        "registration token missing after retry: {retry}"
    );
    let models = call(
        &router,
        "router::models::list",
        json!({ "provider": provider_id }),
    )
    .await
    .expect("model list after retry");
    assert_eq!(models["models"][0]["id"], model_id, "{models}");
    assert_eq!(
        set_calls.load(Ordering::SeqCst),
        expected_set_calls_after_retry
    );

    router.shutdown();
    state.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_static_catalog_write_keeps_provider_and_models_invisible() {
    // catalog write fails before the registry is attempted; retry performs
    // one catalog and one registry write.
    assert_static_registration_failure_is_atomic(1, 3).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_registry_after_static_catalog_rolls_back_before_retry() {
    // catalog persists, registry fails, catalog rollback persists the prior
    // snapshot, then retry performs catalog + registry writes.
    assert_static_registration_failure_is_atomic(2, 5).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn late_failure_from_an_old_registration_cannot_mark_the_new_generation_down() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let entered = Arc::new(tokio::sync::Semaphore::new(0));
    let release = Arc::new(tokio::sync::Semaphore::new(0));
    let provider = register_worker(&engine.url, test_init_options());
    let handler_entered = entered.clone();
    let handler_release = release.clone();
    provider.register_function(
        "provider::generation-race::stream",
        RegisterFunction::new_async(move |_input: Value| {
            let entered = handler_entered.clone();
            let release = handler_release.clone();
            async move {
                entered.add_permits(1);
                release
                    .acquire()
                    .await
                    .expect("release semaphore stays open")
                    .forget();
                Err::<Value, Error>(Error::Remote {
                    code: "function_not_found".into(),
                    message: "delayed failure from the old registration".into(),
                    stacktrace: None,
                })
            }
        }),
    );

    let declaration = json!({
        "id": "generation-race",
        "models": [{
            "id": "generation-race-model",
            "provider": "generation-race",
            "context_window": 1_000,
            "max_output_tokens": 100
        }]
    });
    let first = call(&provider, "router::provider::register", declaration.clone())
        .await
        .expect("first registration");
    let token = first["registration_token"]
        .as_str()
        .expect("registration token")
        .to_string();

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let chat = {
        let consumer = consumer.clone();
        tokio::spawn(async move {
            consumer
                .call(CallRequest {
                    function_id: "router::chat".into(),
                    payload: json!({
                        "writer_ref": writer_ref,
                        "model": "generation-race-model",
                        "messages": []
                    }),
                    action: None,
                    timeout_ms: Some(10_000),
                })
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(3), entered.acquire())
        .await
        .expect("old provider handler was not entered")
        .expect("entered semaphore stays open")
        .forget();

    let mut redeclaration = declaration;
    redeclaration["token"] = json!(token);
    call(&provider, "router::provider::register", redeclaration)
        .await
        .expect("new generation registers before the old failure lands");
    release.add_permits(1);

    let error = tokio::time::timeout(Duration::from_secs(3), chat)
        .await
        .expect("chat resolves after releasing old handler")
        .expect("chat task joins")
        .expect_err("old dispatch still failed");
    assert_eq!(
        remote_code(&error),
        "router/provider_unavailable",
        "{error:?}"
    );
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("consumer channel EOF")
        .expect("consumer pump joins");
    let terminal_count = frames
        .lock()
        .unwrap()
        .iter()
        .filter_map(|frame| serde_json::from_str::<Value>(frame).ok())
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .count();
    assert_eq!(terminal_count, 1, "frames: {:?}", frames.lock().unwrap());

    let providers = call(&router, "router::provider::list", json!({}))
        .await
        .expect("provider list");
    let current = providers["providers"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == "generation-race"))
        .expect("generation-race provider remains registered");
    assert_eq!(
        current["available"], true,
        "late old-generation failure marked the new registration down: {providers}"
    );
    let route = call(
        &router,
        "router::route",
        json!({ "model": "generation-race-model" }),
    )
    .await
    .expect("new registration remains routable");
    assert_eq!(route["provider"], "generation-race", "{route}");

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_only_completion_reaches_a_local_provider_alone_and_tells_it_so() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    let provider = register_worker(&engine.url, test_init_options());
    let seen = Arc::new(std::sync::Mutex::new(Vec::<(String, Value)>::new()));
    for (id, api_url) in [
        ("near", "http://127.0.0.1:9/v1"),
        ("far", "https://api.example.test/v1"),
    ] {
        let seen = seen.clone();
        provider.register_function(
            format!("provider::{id}::stream"),
            RegisterFunction::new_async(move |input: Value| {
                seen.lock()
                    .unwrap()
                    .push((id.to_string(), input["local_only"].clone()));
                async move { Err::<Value, Error>(Error::Handler("no upstream here".into())) }
            }),
        );
        call(
            &provider,
            "router::provider::register",
            json!({
                "id": id,
                "credential_optional": true,
                "defaults": { "api_url": api_url },
                "models": [{ "id": format!("{id}-model"), "provider": id,
                    "context_window": 1_000, "max_output_tokens": 100 }]
            }),
        )
        .await
        .expect("the provider registers");
    }
    let complete = |model: &str, local_only: bool| {
        json!({ "model": model, "local_only": local_only, "retry_max": 0,
            "messages": [{ "role": "user", "timestamp": 1,
                "content": [{ "type": "text", "text": "hi" }] }] })
    };

    let refused = call(
        &router,
        "router::complete",
        complete("far::far-model", true),
    )
    .await
    .expect_err("a remote provider is refused");
    assert_eq!(remote_code(&refused), "router/not_local", "{refused:?}");
    assert!(seen.lock().unwrap().is_empty(), "nothing was sent");

    let _ = call(
        &router,
        "router::complete",
        complete("near::near-model", true),
    )
    .await;
    let _ = call(
        &router,
        "router::complete",
        complete("far::far-model", false),
    )
    .await;
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("near".to_string(), json!(true)),
            ("far".to_string(), Value::Null)
        ]
    );
    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_names_the_malformed_message_field_before_any_provider_call() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    let provider_calls = Arc::new(AtomicU64::new(0));
    let observed = provider_calls.clone();
    provider.register_function(
        "provider::typed::stream",
        typed_async_with_bad_request(
            move |_input: llm_router::types::router::ProviderStreamInput| {
                let observed = observed.clone();
                async move {
                    observed.fetch_add(1, Ordering::SeqCst);
                    Ok::<llm_router::types::router::ProviderStreamOutput, Error>(
                        llm_router::types::router::ProviderStreamOutput { ok: true },
                    )
                }
            },
            {
                let observed = provider_calls.clone();
                move |error| {
                    observed.fetch_add(1, Ordering::SeqCst);
                    Error::Remote {
                        code: "provider/invalid_request".into(),
                        message: format!("bad ProviderStreamInput: {error}"),
                        stacktrace: None,
                    }
                }
            },
        ),
    );
    call(
        &provider,
        "router::provider::register",
        json!({
            "id": "typed",
            "models": [{
                "id": "typed-model",
                "provider": "typed",
                "context_window": 1_000,
                "max_output_tokens": 100
            }]
        }),
    )
    .await
    .expect("typed provider registers");

    // The probe shape that cost a false trail: OpenAI-style string content.
    let error = call(
        &router,
        "router::complete",
        json!({
            "model": "typed-model",
            "messages": [
                {"role": "user", "content": [{"type": "text", "text": "ok"}], "timestamp": 1},
                {"role": "user", "content": "hi"}
            ]
        }),
    )
    .await
    .expect_err("a malformed message is a request error");
    assert_eq!(remote_code(&error), "router/invalid_request", "{error:?}");
    let message = error.to_string();
    assert!(message.contains("messages[1].content"), "{message}");
    assert_eq!(
        provider_calls.load(Ordering::SeqCst),
        0,
        "a malformed request never reaches the provider"
    );

    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_bad_request_is_permanent_and_is_not_retried() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    let handler_calls = Arc::new(AtomicU64::new(0));
    let bad_requests = Arc::new(AtomicU64::new(0));
    let observed_handler_calls = handler_calls.clone();
    let observed_bad_requests = bad_requests.clone();
    provider.register_function(
        "provider::typed::stream",
        typed_async_with_bad_request(
            move |_input: llm_router::types::router::ProviderStreamInput| {
                let handler_calls = observed_handler_calls.clone();
                async move {
                    handler_calls.fetch_add(1, Ordering::SeqCst);
                    Ok::<llm_router::types::router::ProviderStreamOutput, Error>(
                        llm_router::types::router::ProviderStreamOutput { ok: true },
                    )
                }
            },
            move |error| {
                observed_bad_requests.fetch_add(1, Ordering::SeqCst);
                Error::Remote {
                    code: "provider/invalid_request".into(),
                    message: format!("bad ProviderStreamInput: {error}"),
                    stacktrace: None,
                }
            },
        ),
    );
    call(
        &provider,
        "router::provider::register",
        json!({
            "id": "typed",
            "models": [{
                "id": "typed-model",
                "provider": "typed",
                "context_window": 1_000,
                "max_output_tokens": 100
            }]
        }),
    )
    .await
    .expect("typed provider registers");

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let error = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "request_id": "malformed-provider-input",
                "model": "typed-model",
                // Passes the router's shape check; only the provider's typed
                // input knows this block type is not one it accepts.
                "messages": [{
                    "role": "user",
                    "content": [{"type": "not_a_block_type"}],
                    "timestamp": 1
                }]
            }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("provider input rejection remains a typed bus error");
    assert_eq!(remote_code(&error), "provider/invalid_request", "{error:?}");
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel reaches EOF")
        .expect("channel pump joins");

    assert_eq!(handler_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        bad_requests.load(Ordering::SeqCst),
        1,
        "a permanent bad request must not be retried"
    );
    let parsed: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    let terminals: Vec<&Value> = parsed
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .collect();
    assert_eq!(terminals.len(), 1, "frames: {parsed:?}");
    assert_eq!(terminals[0]["type"], "error", "frames: {parsed:?}");
    assert_eq!(
        terminals[0]["error"]["error_kind"], "permanent",
        "frames: {parsed:?}"
    );

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn transient_pre_stream_error_retries_invisibly_with_one_resolution_key() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    let calls = Arc::new(AtomicU64::new(0));
    let resolution_keys = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let observed_calls = calls.clone();
    let observed_keys = resolution_keys.clone();
    provider.register_function(
        "provider::retryable::stream",
        RegisterFunction::new_async(move |input: Value| {
            let calls = observed_calls.clone();
            let resolution_keys = observed_keys.clone();
            async move {
                let attempt = calls.fetch_add(1, Ordering::SeqCst) + 1;
                resolution_keys.lock().unwrap().push(
                    input["resolution_key"]
                        .as_str()
                        .expect("resolution key")
                        .to_string(),
                );
                let writer_ref: StreamChannelRef =
                    serde_json::from_value(input["writer_ref"].clone())
                        .map_err(|error| Error::Serde(error.to_string()))?;
                let writer = open_writer(&writer_ref);
                let model = input["model"].clone();
                if attempt == 1 {
                    writer
                        .send_text(
                            &json!({
                                "type": "error",
                                "error": {
                                    "role": "assistant",
                                    "content": [],
                                    "stop_reason": "error",
                                    "model": model,
                                    "provider": "retryable",
                                    "timestamp": 1,
                                    "error_message": "retry once",
                                    "error_kind": "rate_limited"
                                }
                            })
                            .to_string(),
                        )
                        .await
                        .map_err(|error| Error::Handler(error.to_string()))?;
                    let _ = writer.close().await;
                    return Ok::<Value, Error>(json!({ "ok": true }));
                }

                let message = json!({
                    "role": "assistant",
                    "content": [{ "type": "text", "text": "recovered" }],
                    "stop_reason": "end",
                    "model": model,
                    "provider": "retryable",
                    "timestamp": 2
                });
                for frame in [
                    json!({
                        "type": "start",
                        "partial": {
                            "role": "assistant",
                            "content": [],
                            "stop_reason": "end",
                            "model": model,
                            "provider": "retryable",
                            "timestamp": 2
                        }
                    }),
                    json!({ "type": "done", "message": message }),
                ] {
                    writer
                        .send_text(&frame.to_string())
                        .await
                        .map_err(|error| Error::Handler(error.to_string()))?;
                }
                let _ = writer.close().await;
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        }),
    );
    call(
        &provider,
        "router::provider::register",
        json!({
            "id": "retryable",
            "models": [{
                "id": "retry-model",
                "provider": "retryable",
                "context_window": 1_000,
                "max_output_tokens": 100
            }]
        }),
    )
    .await
    .expect("retryable provider registers");

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let response = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "request_id": "stable-retry-id",
                "model": "retry-model",
                "messages": []
            }),
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
        .expect("second attempt succeeds");
    assert_eq!(response["ok"], true, "{response}");
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel reaches EOF")
        .expect("channel pump joins");

    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        *resolution_keys.lock().unwrap(),
        vec!["stable-retry-id", "stable-retry-id"]
    );
    let parsed: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    assert!(
        parsed.iter().all(|frame| frame["type"] != "error"),
        "the first attempt leaked to the caller: {parsed:?}"
    );
    let terminals = parsed
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .count();
    assert_eq!(terminals, 1, "frames: {parsed:?}");
    assert_eq!(parsed.last().unwrap()["type"], "done", "frames: {parsed:?}");

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn abort_during_retry_backoff_finishes_without_a_second_dispatch() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    let calls = Arc::new(AtomicU64::new(0));
    let error_sent = Arc::new(tokio::sync::Semaphore::new(0));
    let observed_calls = calls.clone();
    let observed_error = error_sent.clone();
    provider.register_function(
        "provider::backoff::stream",
        RegisterFunction::new_async(move |input: Value| {
            let calls = observed_calls.clone();
            let error_sent = observed_error.clone();
            async move {
                calls.fetch_add(1, Ordering::SeqCst);
                let writer_ref: StreamChannelRef =
                    serde_json::from_value(input["writer_ref"].clone())
                        .map_err(|error| Error::Serde(error.to_string()))?;
                let writer = open_writer(&writer_ref);
                writer
                    .send_text(
                        &json!({
                            "type": "error",
                            "error": {
                                "role": "assistant",
                                "content": [],
                                "stop_reason": "error",
                                "model": input["model"],
                                "provider": "backoff",
                                "timestamp": 1,
                                "error_message": "retry later",
                                "error_kind": "transient"
                            }
                        })
                        .to_string(),
                    )
                    .await
                    .map_err(|error| Error::Handler(error.to_string()))?;
                let _ = writer.close().await;
                error_sent.add_permits(1);
                Ok::<Value, Error>(json!({ "ok": true }))
            }
        }),
    );
    call(
        &provider,
        "router::provider::register",
        json!({
            "id": "backoff",
            "models": [{
                "id": "backoff-model",
                "provider": "backoff",
                "context_window": 1_000,
                "max_output_tokens": 100
            }]
        }),
    )
    .await
    .expect("backoff provider registers");

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let chat = {
        let consumer = consumer.clone();
        tokio::spawn(async move {
            consumer
                .call(CallRequest {
                    function_id: "router::chat".into(),
                    payload: json!({
                        "writer_ref": writer_ref,
                        "request_id": "abort-in-backoff",
                        "model": "backoff-model",
                        "messages": []
                    }),
                    action: None,
                    timeout_ms: Some(5_000),
                })
                .await
        })
    };
    tokio::time::timeout(Duration::from_secs(3), error_sent.acquire())
        .await
        .expect("provider did not emit its retryable error")
        .expect("error semaphore stays open")
        .forget();
    // Give the relay ample time to classify the frame and enter the first
    // backoff, whose documented minimum is 500ms.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = Instant::now();
    let aborted = call(
        &router,
        "router::abort",
        json!({ "request_id": "abort-in-backoff" }),
    )
    .await
    .expect("abort request succeeds");
    assert_eq!(aborted["aborted"], true, "{aborted}");
    let response = tokio::time::timeout(Duration::from_millis(350), chat)
        .await
        .unwrap_or_else(|_| panic!("abort waited for retry backoff: {:?}", started.elapsed()))
        .expect("chat task joins")
        .expect("chat returns an aborted response");
    assert_eq!(response["stop_reason"], "aborted", "{response}");
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel reaches EOF")
        .expect("channel pump joins");

    assert_eq!(calls.load(Ordering::SeqCst), 1, "abort started a retry");
    let parsed: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    let terminals: Vec<&Value> = parsed
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .collect();
    assert_eq!(terminals.len(), 1, "frames: {parsed:?}");
    assert_eq!(terminals[0]["type"], "done", "frames: {parsed:?}");
    assert_eq!(
        terminals[0]["message"]["stop_reason"], "aborted",
        "frames: {parsed:?}"
    );

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn extreme_retry_configuration_is_rejected_without_disrupting_chat() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;

    call(
        &router,
        "configuration::set",
        json!({
            "id": "llm-router",
            "value": { "settings": { "retry_max": u32::MAX } }
        }),
    )
    .await
    .expect_err("retry counts above the operational bound must be rejected");

    let consumer = register_worker(&engine.url, test_init_options());
    let completed = call(
        &consumer,
        "router::complete",
        json!({ "model": "live-1", "messages": [] }),
    )
    .await
    .expect("rejected configuration must leave chat healthy");
    assert_eq!(completed["message"]["content"][0]["text"], "live");
    assert_eq!(provider.stream_calls.load(Ordering::SeqCst), 1);

    consumer.shutdown();
    provider.iii.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn router_coded_provider_failure_still_emits_one_terminal_and_eof() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    provider.register_function(
        "provider::coded-error::stream",
        RegisterFunction::new_async(|_input: Value| async move {
            Err::<Value, Error>(Error::Remote {
                code: "router/not_configured".into(),
                message: "provider credentials are not configured".into(),
                stacktrace: None,
            })
        }),
    );
    call(
        &provider,
        "router::provider::register",
        json!({
            "id": "coded-error",
            "models": [{
                "id": "coded-error-model",
                "provider": "coded-error",
                "context_window": 1_000,
                "max_output_tokens": 100
            }]
        }),
    )
    .await
    .expect("provider registers");

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let error = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "coded-error-model",
                "messages": []
            }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("router-coded provider failure remains a typed bus error");
    assert_eq!(remote_code(&error), "router/not_configured", "{error:?}");
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel reaches EOF")
        .expect("channel pump joins");

    let parsed: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    let terminals: Vec<&Value> = parsed
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .collect();
    assert_eq!(terminals.len(), 1, "frames: {parsed:?}");
    assert_eq!(terminals[0]["type"], "error", "frames: {parsed:?}");
    assert_eq!(
        terminals[0]["error"]["error_kind"], "permanent",
        "frames: {parsed:?}"
    );

    consumer.shutdown();
    provider.shutdown();
    router.shutdown();
}

/// The id of the auth function of the listener in
/// [`internal_channel_creation_failure_still_emits_one_terminal_and_eof`].
const NO_CHANNELS_AUTH: &str = "test::no_channels::auth";

#[tokio::test(flavor = "multi_thread")]
async fn internal_channel_creation_failure_still_emits_one_terminal_and_eof() {
    // The router connects through a second listener whose auth denies its
    // session `engine::channels::create`; everything else is exposed. The
    // consumer and the provider use the main listener, so the consumer's
    // channel is valid and only the router's internal channel creation fails.
    let router_port = free_port();
    let Some(engine) = spawn_engine_with_state(|port, _dir| {
        format!(
            r#"workers:
  - name: iii-worker-manager
    config:
      port: {port}
  - name: "iii-worker-manager#no-channels"
    config:
      host: 127.0.0.1
      port: {router_port}
      rbac:
        auth_function_id: {NO_CHANNELS_AUTH}
        expose_functions:
          - match("*")
"#
        )
    })
    .await
    else {
        return;
    };
    let gate = register_worker(&engine.url, test_init_options());
    gate.register_function(
        NO_CHANNELS_AUTH,
        RegisterFunction::new(|_input: Value| {
            Ok::<Value, Error>(json!({ "forbidden_functions": ["engine::channels::create"] }))
        }),
    );

    let consumer = register_worker(&engine.url, test_init_options());
    // The listener authenticates the router's connection with this function.
    let deadline = Instant::now() + Duration::from_secs(5);
    while call(&consumer, NO_CHANNELS_AUTH, json!({})).await.is_err() {
        assert!(
            Instant::now() < deadline,
            "auth function registered in time"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let router = register_worker(
        &format!("ws://127.0.0.1:{router_port}"),
        test_init_options(),
    );
    register_router(router.clone()).await.expect("router boots");
    let denied = call(&router, "engine::channels::create", json!({}))
        .await
        .expect_err("the router's session may not create channels");
    assert_eq!(remote_code(&denied), "FORBIDDEN", "{denied:?}");
    let provider = start_live_provider(&engine.url, ProviderOptions::default()).await;
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;

    let error = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "live-1",
                "messages": []
            }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("internal channel creation failure remains a bus error");
    assert_eq!(
        remote_code(&error),
        "router/stream_setup_failed",
        "{error:?}"
    );
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel reaches EOF")
        .expect("channel pump joins");

    let parsed: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    let terminals: Vec<&Value> = parsed
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .collect();
    assert_eq!(terminals.len(), 1, "frames: {parsed:?}");
    assert_eq!(terminals[0]["type"], "error", "frames: {parsed:?}");
    assert_eq!(
        terminals[0]["error"]["error_kind"], "transient",
        "frames: {parsed:?}"
    );

    gate.shutdown();
    consumer.shutdown();
    provider.iii.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn chat_provider_disappears_before_dispatch_emits_one_terminal_and_eof() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    call(
        &router,
        "router::provider::register",
        json!({
            "id": "ghost",
            "models": [{
                "id": "ghost-model",
                "provider": "ghost",
                "context_window": 1000,
                "max_output_tokens": 100
            }]
        }),
    )
    .await
    .expect("declaration accepted");

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let err = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({
                "writer_ref": writer_ref,
                "model": "ghost-model",
                "messages": []
            }),
            action: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("missing provider function must be a typed error");
    assert_eq!(remote_code(&err), "router/provider_unavailable", "{err:?}");
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel must reach EOF")
        .expect("channel pump joins");

    let parsed: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .map(|frame| serde_json::from_str(frame).expect("valid frame"))
        .collect();
    let terminals: Vec<&Value> = parsed
        .iter()
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .collect();
    assert_eq!(terminals.len(), 1, "frames: {parsed:?}");
    assert_eq!(terminals[0]["type"], "error", "frames: {parsed:?}");
    assert_eq!(
        terminals[0]["error"]["error_kind"], "transient",
        "frames: {parsed:?}"
    );

    let listed = call(&router, "router::provider::list", json!({}))
        .await
        .expect("provider list");
    assert_eq!(listed["providers"][0]["available"], false, "{listed}");
    let route = call(&router, "router::route", json!({ "model": "ghost-model" }))
        .await
        .expect_err("an unavailable catalog owner must not remain routable");
    assert_eq!(
        remote_code(&route),
        "router/provider_unavailable",
        "unexpected routing error: {route:?}"
    );

    consumer.shutdown();
    router.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_frame_completes_even_when_the_provider_handler_lingers() {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_router(router.clone()).await.expect("router boots");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            done_linger_ms: Some(5_000),
            ..Default::default()
        },
    )
    .await;
    call(
        &router,
        "configuration::set",
        json!({
            "id": "llm-router",
            "value": {
                "settings": {
                    "stream_timeout_ms": 1_000,
                    "idle_timeout_ms": 500,
                    "retry_max": 0
                }
            }
        }),
    )
    .await
    .expect("settings update");
    tokio::time::sleep(Duration::from_millis(250)).await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let started = Instant::now();
    let response = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({ "writer_ref": writer_ref, "model": "live-1", "messages": [] }),
            action: None,
            timeout_ms: Some(2_000),
        })
        .await
        .expect("done frame completes chat");
    let elapsed = started.elapsed();
    assert_eq!(response["ok"], true, "{response}");
    assert!(
        elapsed < Duration::from_millis(500),
        "chat waited for the provider RPC after done: {elapsed:?}"
    );
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel EOF")
        .expect("channel pump joins");
    let terminal_count = frames
        .lock()
        .unwrap()
        .iter()
        .filter_map(|frame| serde_json::from_str::<Value>(frame).ok())
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .count();
    assert_eq!(terminal_count, 1, "frames: {:?}", frames.lock().unwrap());

    consumer.shutdown();
    provider.iii.shutdown();
    router.shutdown();
}

/// One `router::chat` against the fake provider under a 1 s stream budget with
/// two in-router retries allowed: checks the error contract, that the provider
/// was dispatched once, and that the caller saw exactly one terminal frame.
/// The idle guard sits above the budget so a slow ping cannot end the call first.
async fn assert_chat_error_under_a_one_second_budget(
    opts: ProviderOptions,
    code: &str,
    kind: &str,
) {
    let engine = engine_or_skip!();
    let router = register_worker(&engine.url, test_init_options());
    register_entry(&router, &BTreeMap::new()).await.unwrap();
    write_entry_value(
        &router,
        json!({ "settings": { "stream_timeout_ms": 1_000, "idle_timeout_ms": 5_000, "retry_max": 2 } }),
    )
    .await
    .unwrap();
    register_router(router.clone()).await.expect("router boots");
    let provider = start_live_provider(&engine.url, opts).await;

    let consumer = register_worker(&engine.url, test_init_options());
    let (writer_ref, frames, pump) = consumer_channel(&consumer).await;
    let response = consumer
        .call(CallRequest {
            function_id: "router::chat".into(),
            payload: json!({ "writer_ref": writer_ref, "model": "live-1", "messages": [] }),
            action: None,
            timeout_ms: Some(15_000),
        })
        .await
        .expect("a stream without a terminal frame still answers router::chat");
    tokio::time::timeout(Duration::from_secs(2), pump)
        .await
        .expect("caller channel EOF")
        .expect("channel pump joins");

    assert_eq!(response["error"]["code"], code, "{response}");
    assert_eq!(response["error"]["kind"], kind, "{response}");
    assert_eq!(
        response["error"]["retryable"],
        kind == "transient",
        "{response}"
    );
    assert_eq!(
        provider.stream_calls.load(Ordering::SeqCst),
        1,
        "the router must not dispatch the provider again"
    );
    let terminals: Vec<Value> = frames
        .lock()
        .unwrap()
        .iter()
        .filter_map(|frame| serde_json::from_str::<Value>(frame).ok())
        .filter(|frame| matches!(frame["type"].as_str(), Some("done" | "error")))
        .collect();
    assert_eq!(terminals.len(), 1, "frames: {:?}", frames.lock().unwrap());
    assert_eq!(terminals[0]["error"]["error_kind"], kind);

    consumer.shutdown();
    provider.iii.shutdown();
    router.shutdown();
}

/// Prevents: the router's own budget cutting a healthy stream and reporting it
/// as a provider disconnect that callers then retry into the same budget.
#[tokio::test(flavor = "multi_thread")]
async fn stream_budget_expiry_mid_stream_is_a_permanent_stream_timeout() {
    assert_chat_error_under_a_one_second_budget(
        ProviderOptions {
            ping_forever: true,
            ..Default::default()
        },
        "router/stream_timeout",
        "permanent",
    )
    .await;
}

/// Prevents: a budget expiry before the first forwarded frame being retried
/// in-router, one whole budget per attempt.
#[tokio::test(flavor = "multi_thread")]
async fn stream_budget_expiry_before_any_frame_is_not_retried() {
    assert_chat_error_under_a_one_second_budget(
        ProviderOptions {
            ping_forever: true,
            skip_start: true,
            ..Default::default()
        },
        "router/stream_timeout",
        "permanent",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn provider_eof_without_a_terminal_frame_stays_stream_incomplete() {
    assert_chat_error_under_a_one_second_budget(
        ProviderOptions {
            eof_after_start: true,
            ..Default::default()
        },
        "router/stream_incomplete",
        "transient",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_fails_fast_when_the_provider_worker_is_gone() {
    // Regression for the completion boundary: a registered provider whose
    // worker is gone emits a terminal error and returns a typed Err. The
    // internal channel drain must still race the pipeline and answer promptly.
    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    // Declaration only — no live worker serves provider::ghost::stream.
    call(
        &router_iii,
        "router::provider::register",
        json!({ "id": "ghost" }),
    )
    .await
    .expect("declaration accepted");

    let consumer = register_worker(&engine.url, test_init_options());
    let started = Instant::now();
    let err = call(
        &consumer,
        "router::complete",
        json!({
            "provider": "ghost",
            "model": "ghost-model",
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
        }),
    )
    .await
    .expect_err("typed error, not a hang");
    assert_eq!(
        remote_code(&err),
        "router/provider_unavailable",
        "got {err:?} after {:?}",
        started.elapsed()
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "must answer well before any drain budget, took {:?}",
        started.elapsed()
    );

    consumer.shutdown();
    router_iii.shutdown();
}

/// A 16 kHz mono 16-bit WAV of `samples` zero samples, base64.
fn silent_wav_base64(samples: u32) -> String {
    use base64::Engine as _;
    let data_len = samples * 2;
    let mut wav = b"RIFF".to_vec();
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&16_000u32.to_le_bytes());
    wav.extend_from_slice(&32_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    wav.resize(wav.len() + data_len as usize, 0);
    base64::engine::general_purpose::STANDARD.encode(wav)
}

#[tokio::test(flavor = "multi_thread")]
async fn speech_surfaces_forward_to_the_provider_and_stay_out_of_the_chat_list() {
    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    // A speech provider on its own connection: one stt and one tts model,
    // both surfaces, no chat stream at all.
    let provider = register_worker(&engine.url, test_init_options());
    provider.register_function(
        "provider::speech::transcribe",
        RegisterFunction::new_async(|input: Value| async move {
            let heard = input["audio_base64"].as_str().map(str::len).unwrap_or(0);
            Ok::<Value, Error>(json!({
                "model": input["model"],
                "text": format!("heard {heard} chars of {}", input["mime"].as_str().unwrap_or("?")),
                "segments": [{ "text": "heard", "start_secs": 0.0, "end_secs": 1.0 }],
                "language": input["language"],
            }))
        }),
    );
    let (sink, requests) = std::sync::mpsc::channel();
    provider.register_function(
        "provider::speech::speak",
        RegisterFunction::new(move |input: Value| {
            let model = input["model"].as_str().unwrap_or("say-1");
            // Half a second of 16 kHz mono silence, with no duration_secs:
            // the router measures it. Word timings only when asked.
            let mut reply = json!({
                "model": model,
                "audio_base64": silent_wav_base64(8_000),
                "mime": if input["format"] == json!("wav") { "audio/wav" } else { "audio/mpeg" },
                "voice": input["voice"],
                "characters_billed": input["text"].as_str().map(str::len),
            });
            if input["words"] == json!(true) {
                reply["words"] = json!([{ "text": "hello", "start": 0.05, "end": 0.45 }]);
            }
            sink.send(input).unwrap();
            Ok::<Value, Error>(reply)
        }),
    );
    let declared = call(
        &provider,
        "router::provider::register",
        json!({
            "id": "speech",
            "models": [
                { "id": "listen-1", "provider": "speech", "context_window": 0, "max_output_tokens": 0,
                  "speech": { "modality": "stt", "languages": ["en"], "streaming": false } },
                { "id": "say-1", "provider": "speech", "context_window": 0, "max_output_tokens": 0,
                  "speech": { "modality": "tts", "languages": ["en"] } }
            ]
        }),
    )
    .await
    .expect("speech provider declares");
    assert_eq!(declared["ok"], json!(true));

    // Default listing is chat only; the speech families list on request.
    let chat = call(&router_iii, "router::models::list", json!({}))
        .await
        .expect("chat list");
    assert_eq!(chat["models"], json!([]));
    let stt = call(
        &router_iii,
        "router::models::list",
        json!({ "modality": "stt" }),
    )
    .await
    .expect("stt list");
    assert_eq!(stt["models"][0]["id"], json!("listen-1"));
    assert_eq!(stt["models"][0]["speech"]["modality"], json!("stt"));
    let any = call(
        &router_iii,
        "router::models::list",
        json!({ "modality": "any" }),
    )
    .await
    .expect("any list");
    assert_eq!(any["models"].as_array().map(Vec::len), Some(2));
    let supports = call(
        &router_iii,
        "router::models::supports",
        json!({ "id": "say-1", "capability": "tts" }),
    )
    .await
    .expect("supports");
    assert_eq!(supports["supported"], json!(true));

    // transcribe finds the provider from the model id and forwards the audio.
    let heard = call(
        &router_iii,
        "router::transcribe",
        json!({ "model": "listen-1", "audio_base64": "UklGRg==", "language": "en" }),
    )
    .await
    .expect("transcribe");
    assert_eq!(heard["provider"], json!("speech"));
    assert_eq!(heard["model"], json!("listen-1"));
    assert_eq!(heard["text"], json!("heard 8 chars of audio/wav"));
    assert_eq!(heard["segments"][0]["text"], json!("heard"));
    assert_eq!(heard["language"], json!("en"));

    // speak by provider alone picks that provider's tts model.
    let said = call(
        &router_iii,
        "router::speak",
        json!({ "provider": "speech", "text": "hello", "voice": "v1", "format": "wav" }),
    )
    .await
    .expect("speak");
    assert_eq!(said["provider"], json!("speech"));
    assert_eq!(said["model"], json!("say-1"));
    assert_eq!(said["mime"], json!("audio/wav"));
    assert_eq!(said["voice"], json!("v1"));
    assert_eq!(said["duration_secs"], json!(0.5));
    assert_eq!(said["characters_billed"], json!(5));
    assert!(said.get("words").is_none(), "no words unless asked: {said}");
    let declined = call(
        &router_iii,
        "router::speak",
        json!({ "provider": "speech", "text": "hello", "words": false, "settings": null }),
    )
    .await
    .expect("words: false is not sent on");
    assert!(declined.get("words").is_none(), "{declined}");

    // Old requests and explicit opt-outs leave both optional fields off the wire.
    for request in [requests.try_recv().unwrap(), requests.try_recv().unwrap()] {
        assert!(request.get("words").is_none(), "{request}");
        assert!(request.get("voice_settings").is_none(), "{request}");
        assert!(request.get("settings").is_none(), "{request}");
    }

    // words: true reaches the provider and its timings reach the caller.
    let timed = call(
        &router_iii,
        "router::speak",
        json!({
            "provider": "speech", "text": "hello", "format": "wav", "words": true,
            "settings": {}
        }),
    )
    .await
    .expect("speak with words");
    assert_eq!(
        timed["words"],
        json!([{ "text": "hello", "start": 0.05, "end": 0.45 }])
    );

    assert!(requests.try_recv().unwrap().get("voice_settings").is_none());

    // Voice settings also work independently of word timings.
    let mut settings = json!({ "stability": 1.0, "similarity_boost": 1.0 });
    call(
        &router_iii,
        "router::speak",
        json!({ "provider": "speech", "text": "hello", "settings": settings }),
    )
    .await
    .expect("speak with voice settings");
    let request = requests.try_recv().unwrap();
    assert_eq!(request["voice_settings"], settings);
    assert!(request.get("words").is_none());

    // Even keys shared with the outer request stay inside voice_settings.
    settings["speed"] = json!(0.9);
    settings["words"] = json!(false);
    let tuned = call(
        &router_iii,
        "router::speak",
        json!({
            "model": "say-1", "text": "hello", "voice": "v1", "format": "opus",
            "language": "en", "speed": 1.1, "words": true, "settings": settings
        }),
    )
    .await
    .expect("speak with words and voice settings");
    assert_eq!(tuned["words"], timed["words"]);
    // The engine stamps the caller after the router sends the request.
    let mut request = requests.try_recv().unwrap();
    request.as_object_mut().unwrap().remove("_caller_worker_id");
    assert_eq!(
        request,
        json!({
            "model": "say-1", "text": "hello", "voice": "v1", "format": "opus",
            "language": "en", "speed": 1.1, "words": true, "voice_settings": settings
        })
    );

    // The wrong family and an absent surface are typed errors, not silence.
    let wrong = call(
        &router_iii,
        "router::transcribe",
        json!({ "model": "say-1", "audio_base64": "UklGRg==" }),
    )
    .await
    .expect_err("a tts model cannot transcribe");
    assert_eq!(remote_code(&wrong), "router/invalid_request");
    let empty = call(
        &router_iii,
        "router::speak",
        json!({ "provider": "speech", "text": "  " }),
    )
    .await
    .expect_err("empty text is refused");
    assert_eq!(remote_code(&empty), "router/invalid_request");

    // A speech model is not a chat target.
    let refused = call(
        &router_iii,
        "router::complete",
        json!({
            "model": "listen-1",
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }]
        }),
    )
    .await
    .expect_err("speech models do not chat");
    assert_eq!(remote_code(&refused), "router/invalid_request");

    provider.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_talk_goes_to_the_provider_it_names_and_to_no_other() {
    use futures::StreamExt;
    use iii_sdk::protocol::ChannelItem;
    use iii_sdk::{InputStream, OutputStream};

    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Talk {
        model: Option<String>,
        instructions: String,
        history: Vec<Value>,
        input: InputStream,
        output: OutputStream,
    }

    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = register_worker(&engine.url, test_init_options());
    // Gives back what it gets, the sound and the messages.
    provider.register_function(
        "provider::talker::talk",
        RegisterFunction::new_async(|talk: Talk| async move {
            let mut said = talk.input.frames();
            while let Some(frame) = said.next().await {
                match frame? {
                    ChannelItem::Binary(sound) => talk.output.write(&sound).await?,
                    ChannelItem::Text(text) => {
                        let message: Value = serde_json::from_str(&text).unwrap();
                        talk.output.send(&message).await?;
                    }
                }
            }
            talk.output.close().await?;
            Ok::<Value, Error>(json!({
                "model": talk.model.unwrap_or("own-choice".into()),
                "seconds": 1.5,
                "reason": format!("{}, {}", talk.instructions, talk.history.len()),
                "confirmed": true,
            }))
        }),
    );
    provider.register_function(
        "provider::talker::talk_options",
        RegisterFunction::new_async(|asked: Value| async move {
            Ok::<Value, Error>(json!({
                "name": "Talker", "state": "ready", "key_name": "TALKER_KEY",
                "model": asked["model"].as_str().unwrap_or("talk-1"),
                "models": [{ "id": "talk-1", "name": "Talk 1", "usd_per_minute": 0.05 }],
                "voice": "ana",
                "voices": [{ "id": "ana", "name": "Ana", "language": "pt-BR" }],
            }))
        }),
    );
    // It talks, and cannot say whether it is able to now.
    provider.register_function(
        "provider::broken::talk",
        RegisterFunction::new_async(|_: Value| async move { Ok::<Value, Error>(json!({})) }),
    );
    provider.register_function(
        "provider::mute::speak",
        RegisterFunction::new_async(|_: Value| async move { Ok::<Value, Error>(json!({})) }),
    );

    let caller = register_worker(&engine.url, test_init_options());
    let options = call(
        &caller,
        "router::talk::options",
        json!({ "model": "talk-2" }),
    )
    .await
    .expect("the ones that talk");
    let providers = options["providers"].as_array().unwrap();
    let states: Vec<_> = providers
        .iter()
        .map(|p| {
            (
                p["provider"].as_str().unwrap(),
                p["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(states, [("broken", "unknown"), ("talker", "ready")]);
    assert_eq!(providers[1]["model"], "talk-2");
    assert_eq!(providers[1]["models"][0]["usd_per_minute"], 0.05);
    let only = call(
        &caller,
        "router::talk::options",
        json!({ "provider": "mute" }),
    )
    .await
    .expect("none is an answer");
    assert_eq!(only, json!({ "providers": [] }));

    let pipe = async || {
        let made = call(
            &caller,
            "engine::channels::create",
            json!({ "buffer_size": null }),
        );
        made.await.expect("a pipe")
    };
    let (say, hear) = (pipe().await, pipe().await);
    let mouth: OutputStream = serde_json::from_value(say["writer"].clone()).unwrap();
    mouth.bind(&caller);
    let read = serde_json::from_value(hear["reader"].clone()).unwrap();
    let mut ear = InputStream::from_ref(read, &caller).unwrap().frames();
    let payload = json!({ "provider": "talker", "instructions": "Be brief.",
        "history": [{ "role": "user", "text": "Oi." }],
        "input": say["reader"], "output": hear["writer"] });
    let talk = tokio::spawn({
        let caller = caller.clone();
        async move { call(&caller, "router::talk", payload).await }
    });
    mouth.write(&[1, 2, 3]).await.unwrap();
    mouth.send(&json!({ "type": "mute" })).await.unwrap();
    let mut next = async || {
        let frame = tokio::time::timeout(Duration::from_secs(5), ear.next()).await;
        frame
            .expect("while it goes on")
            .expect("a frame")
            .expect("readable")
    };
    assert_eq!(next().await, ChannelItem::Binary(vec![1, 2, 3]));
    let ChannelItem::Text(text) = next().await else {
        panic!("a message")
    };
    assert_eq!(
        serde_json::from_str::<Value>(&text).unwrap(),
        json!({ "type": "mute" })
    );
    assert!(!talk.is_finished());
    mouth.close().await.unwrap();
    assert_eq!(
        talk.await.unwrap().expect("its end"),
        json!({ "provider": "talker", "model": "own-choice", "seconds": 1.5,
            "reason": "Be brief., 1", "confirmed": true })
    );

    // Not another in its place, and never one that was not named.
    for (provider, code) in [
        (json!("mute"), "router/no_speech_provider"),
        (json!("talker::talk"), "router/invalid_request"),
    ] {
        let refused = call(
            &caller,
            "router::talk",
            json!({ "provider": provider, "instructions": "",
                "input": say["reader"], "output": hear["writer"] }),
        )
        .await
        .expect_err("it does not talk");
        assert!(refused.to_string().contains(code), "{refused}");
    }

    provider.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_speech_goes_to_its_provider_and_its_text_comes_back_while_it_is_said() {
    use futures::StreamExt;
    use iii_sdk::{InputStream, OutputStream};

    #[derive(serde::Deserialize, schemars::JsonSchema)]
    struct Live {
        model: Option<String>,
        audio: InputStream,
        sample_rate: u32,
        partials: OutputStream,
        language: Option<String>,
    }

    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = register_worker(&engine.url, test_init_options());
    // Counts the bytes of what it hears, and says so at each piece.
    provider.register_function(
        "provider::hearer::transcribe_live",
        RegisterFunction::new_async(|mut live: Live| async move {
            let mut heard = 0;
            while let Some(piece) = live.audio.next().await {
                heard += piece?.len();
                let so_far = json!({ "text": format!("{heard} so far") });
                live.partials.send(&so_far).await?;
            }
            live.partials.close().await?;
            Ok::<Value, Error>(json!({
                "model": live.model.unwrap_or("own-choice".into()),
                "text": format!("{heard} at {} in {}", live.sample_rate, live.language.unwrap_or_default()),
                "duration_secs": 0.2,
            }))
        }),
    );
    for id in ["hearer", "deaf"] {
        let model = json!({ "id": format!("{id}-1"), "provider": id, "context_window": 0,
            "max_output_tokens": 0, "speech": { "modality": "stt", "streaming": true } });
        call(
            &provider,
            "router::provider::register",
            json!({ "id": id, "models": [model] }),
        )
        .await
        .expect("declares");
    }

    let caller = register_worker(&engine.url, test_init_options());
    let (say, said) = futures::channel::mpsc::unbounded::<Result<Vec<u8>, String>>();
    let pipe = call(
        &caller,
        "engine::channels::create",
        json!({ "buffer_size": null }),
    )
    .await
    .expect("a pipe");
    let read = serde_json::from_value(pipe["reader"].clone()).expect("its read end");
    let mut partials = InputStream::from_ref(read, &caller)
        .expect("a stream")
        .messages::<Value>();
    let payload = json!({ "model": "hearer-1", "language": "pt-BR",
        "audio": InputStream::from_stream(said), "partials": pipe["writer"] });
    let live = tokio::spawn({
        let caller = caller.clone();
        async move { call(&caller, "router::transcribe_live", payload).await }
    });
    // Each text comes back while the sound still goes on.
    for (bytes, text) in [(3200, "3200 so far"), (1600, "4800 so far")] {
        say.unbounded_send(Ok(vec![0; bytes])).unwrap();
        let partial = tokio::time::timeout(Duration::from_secs(5), partials.next())
            .await
            .expect("in time")
            .expect("a message")
            .expect("readable");
        assert_eq!(partial, json!({ "text": text }));
    }
    assert!(!live.is_finished());
    drop(say);
    let reply = live.await.unwrap().expect("the final text");
    assert_eq!(
        reply,
        json!({ "provider": "hearer", "model": "hearer-1", "text": "4800 at 16000 in pt-BR",
            "duration_secs": 0.2 })
    );

    // A provider that does not write live says so, with the router's code.
    let refused = call(
        &caller,
        "router::transcribe_live",
        json!({ "provider": "deaf", "audio": InputStream::from_bytes(vec![0; 3200]),
            "partials": pipe["writer"] }),
    )
    .await
    .expect_err("it has no such function");
    assert!(
        refused.to_string().contains("router/no_speech_provider"),
        "{refused}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn voices_list_merges_providers_that_declare_voice_listing() {
    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    // Lists voices and says so; answers the language hint itself.
    provider.register_function(
        "provider::talker::voices",
        RegisterFunction::new_async(|input: Value| async move {
            let all = json!([
                { "id": "anna", "name": "Anna", "languages": ["de-DE"], "gender": "female" },
                { "id": "bob", "name": "Bob", "languages": ["en-US"] }
            ]);
            let voices: Vec<Value> = all
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| match input["language"].as_str() {
                    Some("de") => v["id"] == json!("anna"),
                    _ => true,
                })
                .cloned()
                .collect();
            Ok::<Value, Error>(json!({ "voices": voices }))
        }),
    );
    // Lists voices but cannot reach its upstream right now.
    provider.register_function(
        "provider::keyless::voices",
        RegisterFunction::new_async(|_: Value| async move {
            Err::<Value, Error>(Error::Handler(
                "provider/not_configured: private-marker".into(),
            ))
        }),
    );
    provider.register_function(
        "provider::malformed::voices",
        RegisterFunction::new_async(|_: Value| async move {
            Ok::<Value, Error>(json!({ "voices": "not an array" }))
        }),
    );
    // Has a voices function but declared before the flag: never asked.
    provider.register_function(
        "provider::legacy::voices",
        RegisterFunction::new_async(|_: Value| async move {
            Ok::<Value, Error>(json!({ "voices": [{ "id": "ghost", "name": "Ghost" }] }))
        }),
    );
    let tts = |id: &str, provider: &str| {
        json!({ "id": id, "provider": provider, "context_window": 0, "max_output_tokens": 0,
                "speech": { "modality": "tts" } })
    };
    for (id, flag, model) in [
        ("talker", Some(true), "talk-1"),
        ("legacy", None, "old-1"),
        ("malformed", None, "bad-1"),
        // Declares the flag but registers no voices function.
        ("mute", Some(true), "mute-1"),
        // Neither declares the flag nor serves a voices function.
        ("plain", None, "plain-1"),
        ("keyless", Some(true), "keyless-1"),
    ] {
        let mut declaration = json!({ "id": id, "models": [tts(model, id)] });
        if id == "talker" {
            let mut listen = tts("listen", id);
            listen["speech"]["modality"] = json!("stt");
            declaration["models"].as_array_mut().unwrap().push(listen);
        }
        if let Some(flag) = flag {
            declaration["supports_voice_listing"] = json!(flag);
        }
        let declared = call(&provider, "router::provider::register", declaration)
            .await
            .expect("declares");
        assert_eq!(declared["ok"], json!(true));
    }

    // Everyone who lists voices is asked; a failure is reported, not fatal.
    let all = call(&router_iii, "router::voices::list", json!({}))
        .await
        .expect("voices");
    assert_eq!(
        all["voices"],
        json!([
            { "provider": "talker", "id": "anna", "name": "Anna", "languages": ["de-DE"], "gender": "female" },
            { "provider": "talker", "id": "bob", "name": "Bob", "languages": ["en-US"] }
        ])
    );
    let failed: Vec<&str> = all["errors"]
        .as_array()
        .expect("errors")
        .iter()
        .filter_map(|e| e["provider"].as_str())
        .collect();
    assert_eq!(failed, vec!["keyless", "mute"]);
    assert!(
        all["errors"][0]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("provider/not_configured")),
        "{all}"
    );
    assert!(
        all["errors"][1]["message"]
            .as_str()
            .is_some_and(|m| m.starts_with("router/provider_unavailable")),
        "{all}"
    );

    // The model and language reach the provider; the model is stamped on.
    let german = call(
        &router_iii,
        "router::voices::list",
        json!({ "model": "talk-1", "language": "de" }),
    )
    .await
    .expect("german voices");
    assert_eq!(german["voices"].as_array().map(Vec::len), Some(1));
    assert_eq!(german["voices"][0]["id"], json!("anna"));
    assert_eq!(german["voices"][0]["model"], json!("talk-1"));
    assert!(german.get("errors").is_none(), "{german}");

    // Talker ignores the model hint. Neither spelling may stamp a
    // transcription model onto the voices it returns.
    for input in [
        json!({ "provider": "talker", "model": "listen" }),
        json!({ "model": "talker::listen" }),
    ] {
        let err = call(&router_iii, "router::voices::list", input)
            .await
            .expect_err("not a speech synthesis model");
        assert_eq!(remote_code(&err), "router/no_provider_for_model");
    }

    // A model whose only owner does not list voices says so.
    let old = call(
        &router_iii,
        "router::voices::list",
        json!({ "model": "old-1" }),
    )
    .await
    .expect("old model");
    assert_eq!(old["voices"], json!([]));
    assert_eq!(old["errors"][0]["provider"], json!("legacy"));

    // A named provider is asked even without the flag; one without the
    // surface is the caller's typed error.
    let legacy = call(
        &router_iii,
        "router::voices::list",
        json!({ "provider": "legacy" }),
    )
    .await
    .expect("named legacy provider");
    assert_eq!(legacy["voices"][0]["id"], json!("ghost"));
    for (id, code) in [
        ("mute", "router/provider_unavailable"),
        ("plain", "router/no_voice_listing"),
        ("malformed", "router/bad_provider_response"),
    ] {
        let err = call(
            &router_iii,
            "router::voices::list",
            json!({ "provider": id }),
        )
        .await
        .expect_err("named provider should fail");
        assert_eq!(remote_code(&err), code, "{id}: {err:?}");
    }
    // Retain the provider code without exposing its upstream response.
    assert!(!all.to_string().contains("private-marker"));
    let keyless = call(
        &router_iii,
        "router::voices::list",
        json!({ "provider": "keyless" }),
    )
    .await
    .expect_err("provider error");
    assert_eq!(remote_code(&keyless), "provider/not_configured");
    assert!(!format!("{keyless:?}").contains("private-marker"));
    let ghost = call(
        &router_iii,
        "router::voices::list",
        json!({ "provider": "ghost" }),
    )
    .await
    .expect_err("unknown provider");
    assert_eq!(remote_code(&ghost), "router/unknown_provider");

    provider.shutdown();
    router_iii.shutdown();
}

/// Registers `provider::<id>::embed` on `iii`, counting its calls.
fn register_embedder(iii: &IIIClient, id: &'static str, metadata: Value) -> Arc<AtomicU64> {
    let calls = Arc::new(AtomicU64::new(0));
    let counted = calls.clone();
    iii.register_function(
        format!("provider::{id}::embed"),
        RegisterFunction::new_async(move |input: Value| {
            counted.fetch_add(1, Ordering::SeqCst);
            let vectors = vec![[1.0]; input["input"].as_array().map_or(0, Vec::len)];
            async move {
                Ok::<Value, Error>(json!({ "model": format!("{id}-embed"), "embeddings": vectors }))
            }
        })
        .metadata(metadata),
    );
    calls
}

#[tokio::test]
async fn a_local_only_embed_never_calls_a_remote_provider() {
    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let workers = register_worker(&engine.url, test_init_options());
    let remote = register_embedder(&workers, "cloud", json!({ "internal": true }));
    let local = register_embedder(
        &workers,
        "inproc",
        json!({ "internal": true, "locality": "local" }),
    );
    call(
        &workers,
        "router::provider::register",
        json!({
            "id": "cloud",
            "credential_optional": true,
            "defaults": { "api_url": "https://api.example.test/v1" }
        }),
    )
    .await
    .expect("the remote provider declares");

    let listed = call(&router_iii, "router::provider::list", json!({}))
        .await
        .expect("provider list");
    assert_eq!(listed["providers"][0]["locality"], "remote", "{listed}");
    let any = call(&router_iii, "router::embed::providers", json!({}))
        .await
        .expect("embed providers");
    assert_eq!(any["automatic"], "cloud", "{any}");
    let rows: Vec<_> = any["providers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["id"].as_str().unwrap(), p["locality"].as_str().unwrap()))
        .collect();
    assert_eq!(rows, [("cloud", "remote"), ("inproc", "local")]);
    let only = call(
        &router_iii,
        "router::embed::providers",
        json!({ "local_only": true }),
    )
    .await
    .expect("embed providers");
    assert_eq!(only["automatic"], "inproc", "{only}");

    let embedded = call(
        &router_iii,
        "router::embed",
        json!({ "input": ["a", "b"], "local_only": true }),
    )
    .await
    .expect("the local provider answers");
    assert_eq!(embedded["provider"], "inproc");
    let refused = call(
        &router_iii,
        "router::embed",
        json!({ "input": ["a"], "provider": "cloud", "local_only": true }),
    )
    .await
    .expect_err("a named remote provider is refused");
    assert!(
        refused.to_string().contains("router/not_local"),
        "{refused}"
    );
    assert_eq!(remote.load(Ordering::SeqCst), 0);
    assert_eq!(local.load(Ordering::SeqCst), 1);

    // The same call without the flag still goes to the registered provider.
    let default = call(&router_iii, "router::embed", json!({ "input": ["a"] }))
        .await
        .expect("the remote provider answers");
    assert_eq!(default["provider"], "cloud");
    assert_eq!(remote.load(Ordering::SeqCst), 1);

    workers.shutdown();
    router_iii.shutdown();
}

// ── secret references (`secret://NAME`, `env://NAME`) ──────────────────────

/// Stand-in for the `secrets` worker: `secrets::resolve` answers from a
/// name → value / error-code table (`env://NAME` references under that full
/// key), and `secrets::on-changed` is a private function whose deliver hook
/// calls every matching observer with the Observed envelope and waits for each, so an announcement
/// returns once the router has handled it.
#[derive(Clone)]
struct FakeSecretsWorker {
    iii: IIIClient,
    table: Arc<std::sync::Mutex<HashMap<String, Result<String, String>>>>,
    callers: Arc<std::sync::Mutex<Vec<Value>>>,
}

const SECRETS_ON_CHANGED: &str = "secrets::on-changed";

async fn start_fake_secrets(url: &str) -> FakeSecretsWorker {
    let iii = register_worker(url, test_init_options());
    let fake = FakeSecretsWorker {
        iii: iii.clone(),
        table: Arc::default(),
        callers: Arc::default(),
    };
    let (table, callers) = (fake.table.clone(), fake.callers.clone());
    iii.register_function(
        "secrets::resolve",
        RegisterFunction::new_async(move |input: Value| {
            callers.lock().unwrap().push(
                input
                    .get("_caller_worker_id")
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            let reference = input["ref"].as_str().unwrap_or_default();
            let name = reference
                .strip_prefix("secret://")
                .unwrap_or(reference)
                .to_string();
            let answer = table.lock().unwrap().get(&name).cloned();
            async move {
                match answer {
                    Some(Ok(value)) => Ok(json!({ "name": name, "value": value })),
                    Some(Err(code)) => Err(Error::Remote {
                        code,
                        message: format!("secret {name}"),
                        stacktrace: None,
                    }),
                    None => Err(Error::Remote {
                        code: "SECRET_NOT_FOUND".into(),
                        message: format!("secret {name}"),
                        stacktrace: None,
                    }),
                }
            }
        }),
    );
    {
        let iii_for_deliver = iii.clone();
        iii.on_observation_deliver_for(
            SECRETS_ON_CHANGED,
            move |call: Call, observers: Vec<Observer>| {
                let iii = iii_for_deliver.clone();
                async move {
                    // What the engine delivers to an observer capturing
                    // [output]: the Observed envelope, the event (this
                    // function returns its input) under `output`.
                    for observer in observers.iter().filter(|obs| obs.matches(&call)) {
                        let envelope = json!({
                            "observer_id": observer.id(),
                            "function_id": SECRETS_ON_CHANGED,
                            "status": "success",
                            "output": call.input.clone(),
                        });
                        iii.call(CallRequest::observer(observer, envelope)).await?;
                    }
                    Ok(call.input)
                }
            },
        );
    }
    iii.register_function(
        SECRETS_ON_CHANGED,
        RegisterFunction::new(|event: Value| Ok::<_, Error>(event))
            .description("fake secrets worker: a secret changed")
            .private(),
    );
    fake
}

impl FakeSecretsWorker {
    fn set(&self, name: &str, outcome: Result<&str, &str>) {
        self.table
            .lock()
            .unwrap()
            .insert(name.into(), outcome.map(String::from).map_err(String::from));
    }

    /// Call `secrets::on-changed`, which reaches the router's observer
    /// synchronously, once that observer (pending until this late function
    /// registered) is active.
    async fn announce(&self, name: &str, action: &str) {
        self.announce_ref(name, &format!("secret://{name}"), action)
            .await;
    }

    async fn announce_ref(&self, name: &str, reference: &str, action: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.iii.is_observed(SECRETS_ON_CHANGED) {
            assert!(
                Instant::now() < deadline,
                "the router's observer of secrets::on-changed never became active"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        call(
            &self.iii,
            SECRETS_ON_CHANGED,
            json!({ "name": name, "ref": reference, "action": action, "updated_at": "2026-10-02T00:00:00Z" }),
        )
        .await
        .expect("secrets::on-changed reaches the router's observer");
    }
}

async fn wait_for_count(counter: &AtomicU64, above: u64, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while counter.load(Ordering::SeqCst) <= above {
        assert!(Instant::now() < deadline, "{what} never happened");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn secret_reference_resolves_late_and_follows_secret_changes() {
    let engine = engine_or_skip!();
    let env_var = "LLM_ROUTER_IT_SECRET_REF_ENV_KEY";
    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::set_var(env_var, "sk-env-must-not-win") };

    // The router boots BEFORE the secrets worker exists.
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots without a secrets worker");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            credential_env_var: Some(env_var.into()),
            ..Default::default()
        },
    )
    .await;
    let resolve = json!({ "id": "real", "token": provider.token });
    call(
        &router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": { "real": { "api_key": "secret://REAL_KEY" } } } }),
    )
    .await
    .unwrap();

    // Secrets worker absent: reported, never forwarded, and the env key does
    // not take over from the explicit reference.
    let res = call_until(
        &provider.iii,
        "router::provider::resolve",
        resolve.clone(),
        |v| v["credential_source"] == json!("secret"),
    )
    .await;
    assert_eq!(res["configured"], false);
    assert_eq!(res["source"], "none");
    assert_eq!(res["credential"], Value::Null);
    assert_eq!(res["credential_ref"], "secret://REAL_KEY");
    assert!(
        res["credential_error"]
            .as_str()
            .is_some_and(|e| e.starts_with("secrets worker is not running")),
        "{res}"
    );

    // The secrets worker arrives: the reference resolves without a restart.
    let secrets = start_fake_secrets(&engine.url).await;
    secrets.set("REAL_KEY", Ok("sk-from-secrets"));
    let res = call_until(
        &provider.iii,
        "router::provider::resolve",
        resolve.clone(),
        |v| v["configured"] == json!(true),
    )
    .await;
    assert_eq!(res["credential"]["key"], "sk-from-secrets");
    assert_eq!(
        res["source"], "config",
        "providers keep their source values"
    );
    assert_eq!(res["credential_source"], "secret");
    assert!(res.get("credential_error").is_none(), "{res}");
    assert!(
        secrets.callers.lock().unwrap().iter().all(Value::is_string),
        "the engine stamps the caller the secrets worker authorizes"
    );

    let list = call(&router_iii, "router::provider::list", json!({}))
        .await
        .unwrap();
    let real = list["providers"]
        .as_array()
        .and_then(|rows| rows.iter().find(|row| row["id"] == "real"))
        .cloned()
        .expect("provider listed");
    assert_eq!(real["configured"], true);
    assert_eq!(real["credential_source"], "secret");
    assert_eq!(real["credential_ref"], "secret://REAL_KEY");
    assert!(real.get("credential_error").is_none(), "{real}");
    assert!(
        !list.to_string().contains("sk-from-secrets"),
        "provider::list never carries a value"
    );

    // Rotation announced on secrets::on-changed: the router serves the new value
    // and nudges the provider to drop its cached resolve.
    let ready_before = provider.ready_calls.load(Ordering::SeqCst);
    secrets.set("REAL_KEY", Ok("sk-rotated"));
    secrets.announce("REAL_KEY", "rotated").await;
    let res = call(&provider.iii, "router::provider::resolve", resolve.clone())
        .await
        .unwrap();
    assert_eq!(res["credential"]["key"], "sk-rotated");
    wait_for_count(
        &provider.ready_calls,
        ready_before,
        "credential refresh nudge after rotation",
    )
    .await;

    // Access revoked, then deleted: actionable errors, never the old value.
    secrets.set("REAL_KEY", Err("SECRET_FORBIDDEN"));
    secrets.announce("REAL_KEY", "access_changed").await;
    let res = call(&provider.iii, "router::provider::resolve", resolve.clone())
        .await
        .unwrap();
    assert_eq!(res["configured"], false);
    assert_eq!(res["credential"], Value::Null);
    assert_eq!(
        res["credential_error"],
        "llm-router is not allowed to read secret REAL_KEY; add llm-router to the secret's consumers"
    );

    secrets.set("REAL_KEY", Err("SECRET_NOT_FOUND"));
    secrets.announce("REAL_KEY", "deleted").await;
    let res = call(&provider.iii, "router::provider::resolve", resolve.clone())
        .await
        .unwrap();
    assert!(
        res["credential_error"]
            .as_str()
            .is_some_and(|e| e.starts_with("secret REAL_KEY not found in the secrets worker")),
        "{res}"
    );

    // Chat refuses with that reason instead of dispatching to the provider.
    let streams_before = provider.stream_calls.load(Ordering::SeqCst);
    let consumer = register_worker(&engine.url, test_init_options());
    let err = call(
        &consumer,
        "router::complete",
        json!({
            "provider": "real",
            "model": "live-1",
            "messages": [{ "role": "user", "content": [{ "type": "text", "text": "hi" }], "timestamp": 1 }],
        }),
    )
    .await
    .expect_err("an unresolvable reference fails before dispatch");
    assert_eq!(remote_code(&err), "router/not_configured", "{err:?}");
    assert!(
        err.to_string().contains("secret REAL_KEY not found"),
        "{err}"
    );
    assert_eq!(provider.stream_calls.load(Ordering::SeqCst), streams_before);

    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::remove_var(env_var) };
    consumer.shutdown();
    secrets.iii.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn env_reference_resolves_through_secrets_and_follows_env_edits() {
    let engine = engine_or_skip!();
    // The router's own variable of the same name never stands in for it.
    let env_var = "LLM_ROUTER_IT_ENV_REF_KEY";
    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::set_var(env_var, "sk-router-env-must-not-win") };
    let secrets = start_fake_secrets(&engine.url).await;
    let reference = format!("env://{env_var}");
    secrets.set(&reference, Ok("sk-from-dotenv"));

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = start_live_provider(
        &engine.url,
        ProviderOptions {
            credential_env_var: Some(env_var.into()),
            ..Default::default()
        },
    )
    .await;
    let resolve = json!({ "id": "real", "token": provider.token });
    call(
        &router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": { "real": { "api_key": reference } } } }),
    )
    .await
    .unwrap();

    // Until the configuration lands, the provider's declared variable is the
    // fallback, so wait for the reference rather than for any credential.
    let res = call_until(
        &provider.iii,
        "router::provider::resolve",
        resolve.clone(),
        |v| v["configured"] == json!(true) && v["credential_ref"] == json!(reference),
    )
    .await;
    assert_eq!(res["credential"]["key"], "sk-from-dotenv");
    assert_eq!(res["credential_source"], "secret");
    assert_eq!(res["credential_ref"], reference);

    // An edit to .env, announced by the secrets worker, is served at once.
    let ready_before = provider.ready_calls.load(Ordering::SeqCst);
    secrets.set(&reference, Ok("sk-edited-in-dotenv"));
    secrets.announce_ref(env_var, &reference, "rotated").await;
    let res = call(&provider.iii, "router::provider::resolve", resolve.clone())
        .await
        .unwrap();
    assert_eq!(res["credential"]["key"], "sk-edited-in-dotenv");
    wait_for_count(
        &provider.ready_calls,
        ready_before,
        "credential refresh nudge after an .env edit",
    )
    .await;

    // Removed from .env: reported in those words, and the router's own
    // variable still does not take over.
    secrets.set(&reference, Err("SECRET_NOT_FOUND"));
    secrets.announce_ref(env_var, &reference, "deleted").await;
    let res = call(&provider.iii, "router::provider::resolve", resolve.clone())
        .await
        .unwrap();
    assert_eq!(res["configured"], false);
    assert_eq!(res["credential"], Value::Null);
    assert!(
        res["credential_error"]
            .as_str()
            .is_some_and(|e| e.starts_with(&format!(
                "environment variable {env_var} is not set in the project's .env"
            ))),
        "{res}"
    );

    // SAFETY: test-only; nothing else reads or writes this variable while the test runs.
    unsafe { std::env::remove_var(env_var) };
    secrets.iii.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn pasting_a_secret_reference_is_resolvable_when_discovery_runs() {
    let engine = engine_or_skip!();
    let secrets = start_fake_secrets(&engine.url).await;
    secrets.set("PASTED_KEY", Ok("sk-pasted-through-secrets"));

    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    // A provider whose discovery records what router::provider::resolve
    // handed it at that moment.
    let provider_iii = register_worker(&engine.url, test_init_options());
    let token_cell: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
    let seen: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    {
        let (iii, token_cell, seen) = (provider_iii.clone(), token_cell.clone(), seen.clone());
        provider_iii.register_function(
            "provider::sec::refresh_models",
            RegisterFunction::new_async(move |_input: Value| {
                let (iii, seen) = (iii.clone(), seen.clone());
                let token = token_cell.lock().unwrap().clone();
                async move {
                    let resolved = call(
                        &iii,
                        "router::provider::resolve",
                        json!({ "id": "sec", "token": token }),
                    )
                    .await?;
                    seen.lock().unwrap().push(resolved);
                    Ok::<Value, Error>(json!({ "ok": true, "count": 0 }))
                }
            }),
        );
    }
    let declared = call(
        &provider_iii,
        "router::provider::register",
        json!({ "id": "sec", "supports_model_listing": true }),
    )
    .await
    .expect("provider declared");
    *token_cell.lock().unwrap() = declared["registration_token"].as_str().map(String::from);

    call(
        &router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": { "sec": { "api_key": "secret://PASTED_KEY" } } } }),
    )
    .await
    .unwrap();

    let deadline = Instant::now() + Duration::from_secs(10);
    let first = loop {
        if let Some(first) = seen.lock().unwrap().first().cloned() {
            break first;
        }
        assert!(Instant::now() < deadline, "debounced discovery never ran");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    assert_eq!(first["configured"], true, "{first}");
    assert_eq!(first["credential"]["key"], "sk-pasted-through-secrets");
    assert_eq!(first["credential_ref"], "secret://PASTED_KEY");

    provider_iii.shutdown();
    secrets.iii.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_reads_the_key_of_now_and_spends_only_for_a_caller_who_said_so() {
    let engine = engine_or_skip!();
    let secrets = start_fake_secrets(&engine.url).await;
    secrets.set("TALKER_KEY", Ok("key-one"));
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");

    let provider = register_worker(&engine.url, test_init_options());
    let token: Arc<std::sync::Mutex<Value>> = Arc::default();
    let asked: Arc<std::sync::Mutex<Vec<(Value, Value)>>> = Arc::default();
    {
        let (iii, token, asked) = (provider.clone(), token.clone(), asked.clone());
        provider.register_function(
            "provider::talker::check",
            RegisterFunction::new_async(move |input: Value| {
                let (iii, token, asked) = (iii.clone(), token.clone(), asked.clone());
                async move {
                    let who = json!({ "id": "talker", "token": *token.lock().unwrap() });
                    let resolved = call(&iii, "router::provider::resolve", who).await?;
                    let key = resolved["credential"]["key"].clone();
                    asked.lock().unwrap().push((input["spend"].clone(), key));
                    Ok::<Value, Error>(json!({ "checks": [
                        { "id": "signs_in", "name": "Signs in", "state": "yes", "says": "Known." }
                    ] }))
                }
            }),
        );
    }
    // One nobody declared to the router: it is never asked.
    let strangers = Arc::new(AtomicU64::new(0));
    let counted = strangers.clone();
    provider.register_function(
        "provider::stranger::check",
        RegisterFunction::new_async(move |_: Value| {
            counted.fetch_add(1, Ordering::SeqCst);
            async move { Ok::<Value, Error>(json!({ "checks": [] })) }
        }),
    );
    for id in ["talker", "silent"] {
        let model = json!({ "id": "talk-1", "provider": id, "context_window": 0,
                            "max_output_tokens": 0, "speech": { "modality": "tts" } });
        let declared = call(
            &provider,
            "router::provider::register",
            json!({ "id": id, "models": [model] }),
        )
        .await
        .expect("declares");
        if id == "talker" {
            *token.lock().unwrap() = declared["registration_token"].clone();
        }
    }
    call(
        &router_iii,
        "configuration::set",
        json!({ "id": "llm-router", "value": { "providers": { "talker": { "api_key": "secret://TALKER_KEY" } } } }),
    )
    .await
    .unwrap();
    call_until(
        &provider,
        "router::provider::resolve",
        json!({ "id": "talker", "token": *token.lock().unwrap() }),
        |v| v["credential"]["key"] == "key-one",
    )
    .await;

    // Replaced in the vault, and nobody told the router.
    secrets.set("TALKER_KEY", Ok("key-two"));
    let person = register_worker(&engine.url, test_init_options());
    for (said, spends) in [
        (json!({}), false),
        (json!({ "spend": null }), false),
        (json!({ "spend": false }), false),
        (json!({ "spend": true }), true),
    ] {
        let mut request = said.clone();
        request["provider"] = json!("talker");
        let reply = call(&person, "router::provider::check", request)
            .await
            .expect("checks");
        assert_eq!(reply["supported"], json!(true));
        assert_eq!(reply["checks"][0]["state"], json!("yes"));
        let (spend, key) = asked.lock().unwrap().pop().expect("the provider was asked");
        assert_eq!(spend, json!(spends), "{said}");
        assert_eq!(key, json!("key-two"));
    }

    let silent = json!({ "provider": "silent" });
    let reply = call(&person, "router::provider::check", silent)
        .await
        .expect("a provider without a check is no error");
    assert_eq!(reply["supported"], json!(false));
    let stranger = json!({ "provider": "stranger", "spend": true });
    let err = call(&person, "router::provider::check", stranger)
        .await
        .expect_err("not registered");
    assert_eq!(remote_code(&err), "router/unknown_provider");
    assert_eq!(strangers.load(Ordering::SeqCst), 0);

    person.shutdown();
    provider.shutdown();
    secrets.iii.shutdown();
    router_iii.shutdown();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_search_reaches_the_provider_and_an_account_with_more_voices_is_named() {
    let engine = engine_or_skip!();
    let router_iii = register_worker(&engine.url, test_init_options());
    register_router(router_iii.clone())
        .await
        .expect("router boots");
    let provider = register_worker(&engine.url, test_init_options());
    let asked: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
    // `searcher` looks through its whole account; `small` answers what it has.
    for id in ["searcher", "small"] {
        let asked = asked.clone();
        provider.register_function(
            format!("provider::{id}::voices"),
            RegisterFunction::new_async(move |input: Value| {
                asked
                    .lock()
                    .unwrap()
                    .push(input.get("search").cloned().unwrap_or_default());
                async move {
                    let voices =
                        json!([{ "id": "anna", "name": "Anna" }, { "id": "bob", "name": "Bob" }]);
                    Ok::<Value, Error>(match (id, input["search"].is_string()) {
                        // Found by something the router does not see.
                        ("searcher", true) => {
                            json!({ "voices": [{ "id": "z", "name": "Zoe" }], "searched": true })
                        }
                        ("searcher", false) => json!({ "voices": voices, "more": true }),
                        _ => json!({ "voices": voices }),
                    })
                }
            }),
        );
        let model = json!({ "id": "talk-1", "provider": id, "context_window": 0,
                            "max_output_tokens": 0, "speech": { "modality": "tts" } });
        call(
            &provider,
            "router::provider::register",
            json!({ "id": id, "models": [model], "supports_voice_listing": true }),
        )
        .await
        .expect("declares");
    }

    let ids = |reply: &Value| -> Vec<String> {
        let voices = reply["voices"].as_array().expect("voices").iter();
        voices
            .map(|v| format!("{}/{}", v["provider"], v["id"]).replace('"', ""))
            .collect()
    };
    let all = call(&router_iii, "router::voices::list", json!({}))
        .await
        .expect("voices");
    assert_eq!(
        ids(&all),
        ["searcher/anna", "searcher/bob", "small/anna", "small/bob"]
    );
    assert_eq!(all["more"], json!(["searcher"]));
    assert_eq!(
        std::mem::take(&mut *asked.lock().unwrap()),
        [Value::Null, Value::Null]
    );

    let found = call(
        &router_iii,
        "router::voices::list",
        json!({ "search": "ann" }),
    )
    .await
    .expect("voices");
    assert_eq!(ids(&found), ["searcher/z", "small/anna"]);
    assert!(found.get("more").is_none(), "{found}");
    assert_eq!(*asked.lock().unwrap(), [json!("ann"), json!("ann")]);

    provider.shutdown();
    router_iii.shutdown();
}
