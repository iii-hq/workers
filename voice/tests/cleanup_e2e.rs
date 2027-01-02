//! Voice and llm-router on a fresh engine. Set LLM_ROUTER_BIN to the built
//! router. The shared fixture finds iii and State, or skips the test.
#[path = "../../llm-router/tests/support/engine_fixture.rs"]
mod engine_fixture;

use std::ffi::OsStr;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use engine_fixture::{Engine, open_writer, test_init_options};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source, register_worker};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

const SAID: &str = "the order leaves at eight";
const CLEAN: &str = "The order leaves at eight.";
const CHOSEN: &str = "away::scribe";

struct Worker(Child);

impl Worker {
    fn start(binary: &OsStr, engine: &Engine) -> Self {
        Self(
            Command::new(binary)
                .args(["--url", &engine.url])
                .current_dir(&engine.dir)
                .env("HOME", &engine.dir)
                .env("III_URL", &engine.url)
                .env("III_ENGINE_WS_URL", &engine.url)
                .env("OTEL_ENABLED", "false")
                .env_remove("III_CONFIG_NAME")
                .env_remove("III_COMPOSE_NAMESPACE")
                .spawn()
                .unwrap_or_else(|e| panic!("starting {binary:?}: {e}")),
        )
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Value {
    iii.call(CallRequest {
        timeout_ms: Some(20_000),
        ..CallRequest::new(id, payload)
    })
    .await
    .unwrap_or_else(|e| panic!("{id}: {e}"))
}

async fn wait_for(iii: &IIIClient, id: &str, payload: Value, ready: impl Fn(&Value) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let reply = call(iii, id, payload.clone()).await;
        if ready(&reply) {
            return;
        }
        assert!(Instant::now() < deadline, "{id} still says {reply}");
        sleep(Duration::from_millis(100)).await;
    }
}

async fn choose(iii: &IIIClient, model: &str, provider_chosen: bool) {
    let entry = json!({ "id": "llm-router", "value": { "writing": { "model": model } } });
    call(iii, "configuration::set", entry).await;
    wait_for(iii, "router::kinds", json!({}), |reply| {
        reply["chosen_model"] == CHOSEN && reply["provider_chosen"] == provider_chosen
    })
    .await;
}

async fn answer(id: &str, input: Value) -> Result<Value, Error> {
    let writer_ref = serde_json::from_value(input["writer_ref"].clone()).unwrap();
    let writer = open_writer(&writer_ref);
    let done = json!({ "type": "done", "message": {
        "role": "assistant", "content": [{ "type": "text", "text": CLEAN }],
        "stop_reason": "end", "model": input["model"], "provider": id, "timestamp": 1
    } });
    writer.send_text(&done.to_string()).await?;
    let _ = writer.close().await;
    Ok(json!({ "ok": true }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_provider_must_be_named_to_clean_up_a_dictation() {
    let Some(router) = std::env::var_os("LLM_ROUTER_BIN") else {
        eprintln!("skipping: set LLM_ROUTER_BIN to the built llm-router");
        return;
    };
    let engine = engine_or_skip!();
    let _router = Worker::start(&router, &engine);
    let _voice = Worker::start(OsStr::new(env!("CARGO_BIN_EXE_voice")), &engine);
    let iii = register_worker(&engine.url, test_init_options());
    for id in ["router::on_config_changed", "voice::cleanup"] {
        wait_for(
            &iii,
            "engine::functions::info",
            json!({ "function_ids": [id] }),
            |reply| {
                let found = &reply["functions"][0];
                found["function_id"] == id && found.get("error").is_none()
            },
        )
        .await;
    }

    let (sent, mut asked) = mpsc::unbounded_channel();
    let choices = [("here", "local", "pencil"), ("away", "remote", "scribe")];
    for (id, locality, model) in choices {
        let sent = sent.clone();
        iii.register_function(
            format!("provider::{id}::stream"),
            RegisterFunction::new_async(move |input: Value| {
                let text = &input["messages"][0]["content"][0]["text"];
                sent.send((id, json!([input["model"], text]))).unwrap();
                answer(id, input)
            }),
        );
        let declaration = json!({
            "id": id, "locality": locality, "credential_optional": true,
            "default_models": [model],
            "models": [{
                "id": model, "provider": id, "context_window": 8192, "max_output_tokens": 1024
            }]
        });
        call(&iii, "router::provider::register", declaration).await;
    }

    let listed = call(&iii, "router::provider::list", json!({})).await;
    let providers = listed["providers"].as_array().unwrap();
    for (id, locality, _) in choices {
        let provider = providers.iter().find(|p| p["id"] == id).unwrap();
        assert_eq!(provider["locality"], locality);
        assert!(
            provider["available"] == true && provider["configured"] == true,
            "{provider}"
        );
    }

    // Count even a completion the router refuses before it asks a provider.
    iii.register_function(
        "probe::completion",
        RegisterFunction::new_async(move |event: Value| {
            sent.send(("router::complete", event["error"].clone()))
                .unwrap();
            async { Ok::<Value, Error>(Value::Null) }
        }),
    );
    let source = Source::function("router::complete").capture([Capture::Output, Capture::Error]);
    let observer = iii.observe(source, "probe::completion");
    timeout(Duration::from_secs(10), observer.ready())
        .await
        .unwrap()
        .unwrap();

    let cleanup = || {
        call(
            &iii,
            "voice::cleanup",
            json!({ "text": SAID, "agreed": ["away"] }),
        )
    };
    choose(&iii, "scribe", false).await;
    let kept = cleanup().await;
    assert_eq!(kept["text"], SAID, "{kept}");
    assert_eq!(kept["cleanup_problem"]["code"], "choose_model", "{kept}");
    assert!(kept["cleanup_model"].is_null());

    choose(&iii, CHOSEN, true).await;
    assert!(
        asked.try_recv().is_err(),
        "the short name asked for a completion"
    );
    let cleaned = cleanup().await;
    assert_eq!(cleaned["text"], CLEAN, "{cleaned}");
    assert_eq!(cleaned["raw_text"], SAID);
    assert_eq!(cleaned["cleanup_model"], CHOSEN);
    assert_eq!(asked.try_recv().unwrap(), ("away", json!(["scribe", SAID])));
    let completed = timeout(Duration::from_secs(5), asked.recv()).await.unwrap();
    assert_eq!(completed, Some(("router::complete", Value::Null)));
    assert!(asked.try_recv().is_err());
    iii.shutdown_async().await;
}
