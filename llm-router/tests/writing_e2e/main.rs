//! Titles and drafts by the built router on a real engine, with the real state
//! worker and `provider-openai`. `tests/writing_e2e/run-tests.sh` builds them
//! and starts this.
#[path = "../support/engine_fixture.rs"]
mod engine_fixture;
mod model;

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use engine_fixture::{Engine, spawn_engine, test_init_options};
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient, RegisterFunction, register_worker};
use model::{
    ALL_AT_THEIR_LIMIT, FIRST, FIRST_AT_ITS_LIMIT, FIRST_CUT_OFF, FIRST_STALLS, MARKER, Model,
    REFUSED, SECOND, SHOWS_THE_GOAL,
};
use serde_json::{Value, json};

struct Worker {
    process: Child,
    /// Everything it printed.
    log: PathBuf,
}

impl Worker {
    fn start(binary: &OsStr, engine: &Engine) -> Self {
        let name = Path::new(binary).file_name().expect("a file");
        let log = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(name)
            .with_extension("log");
        let out = File::create(&log).expect("a log file");
        let process = Command::new(binary)
            .args(["--url", &engine.url])
            .current_dir(&engine.dir)
            .env("HOME", &engine.dir)
            // The router's normal level. At `trace` it logs every message of the
            // engine, texts included.
            .env("RUST_LOG", "info")
            .stdout(out.try_clone().expect("the same log file"))
            .stderr(out)
            .spawn()
            .expect("the worker starts");
        Self { process, log }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn built(variable: &str) -> OsString {
    std::env::var_os(variable)
        .unwrap_or_else(|| panic!("{variable} is not set, start tests/writing_e2e/run-tests.sh"))
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        // Longer than a title takes when a model doesn't answer.
        timeout_ms: Some(110_000),
        ..CallRequest::new(id, payload)
    })
    .await
}

/// Call again until the answer is the expected one.
async fn wait_for(iii: &IIIClient, id: &str, payload: Value, expected: impl Fn(&Value) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(40);
    loop {
        let answer = call(iii, id, payload.clone()).await;
        if answer.as_ref().is_ok_and(&expected) {
            return;
        }
        assert!(Instant::now() < deadline, "{id} still says {answer:?}");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Save the router's whole entry.
async fn save_settings(iii: &IIIClient, entry: Value) -> Result<Value, Error> {
    let entry = json!({ "id": "llm-router", "value": entry });
    call(iii, "configuration::set", entry).await
}

async fn title(iii: &IIIClient, text: &str) -> Result<Value, Error> {
    let text = format!("{text}, {MARKER}");
    call(
        iii,
        "router::title",
        json!({ "kind": "note", "text": text }),
    )
    .await
}

/// The code of an error, which must not repeat the text.
fn code(answer: Result<Value, Error>) -> String {
    let error = answer.expect_err("an error");
    assert!(!format!("{error:?}").contains(MARKER), "{error:?}");
    match error {
        Error::Remote { code, .. } => code,
        other => panic!("an error without a code: {other:?}"),
    }
}

fn models(asked: &[Value]) -> Vec<&str> {
    asked.iter().filter_map(|a| a["model"].as_str()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs an engine and the built workers, start tests/writing_e2e/run-tests.sh"]
async fn titles_and_drafts_on_a_real_engine() {
    let engine = spawn_engine().await.expect("an engine and a state worker");
    let model = Model::start();
    let iii = register_worker(&engine.url, test_init_options());

    let router = Worker::start(OsStr::new(env!("CARGO_BIN_EXE_llm-router")), &engine);
    let _provider = Worker::start(&built("PROVIDER_OPENAI_BIN"), &engine);
    wait_for(&iii, "router::provider::list", json!({}), |answer| {
        answer["providers"][0]["id"] == "openai"
    })
    .await;
    let openai = json!({ "api_key": "made-up", "api_url": model.url });
    let settings = json!({ "providers": { "openai": openai } });
    save_settings(&iii, settings.clone())
        .await
        .expect("the router's settings are saved");
    wait_for(
        &iii,
        "provider::openai::refresh_models",
        json!({}),
        |answer| answer["count"] == 2,
    )
    .await;

    // The router asks the engine for the kinds, and only for them.
    let kinds = call(&iii, "router::kinds", json!({})).await.unwrap();
    assert_eq!(kinds["complete"], true, "{kinds}");

    // A normal title.
    let written = title(&iii, "Call the dentist").await.unwrap();
    assert_eq!(written["title"], format!("Named by {FIRST}"));
    assert_eq!(written["model"], format!("openai::{FIRST}"));
    assert_eq!(written["usage"]["output"], 9, "{written}");
    assert_eq!(models(&model.asked()), [FIRST]);

    // The next model writes when the first can't, or runs out of tokens.
    for text in [FIRST_AT_ITS_LIMIT, FIRST_CUT_OFF] {
        let written = title(&iii, text).await.unwrap();
        assert_eq!(written["title"], format!("Named by {SECOND}"), "{text}");
        assert_eq!(written["model"], format!("openai::{SECOND}"), "{text}");
        assert_eq!(models(&model.asked()), [FIRST, SECOND], "{text}");
    }

    // One that doesn't answer is hung up on for real, and the next one writes.
    let written = title(&iii, FIRST_STALLS).await.unwrap();
    assert_eq!(written["model"], format!("openai::{SECOND}"));
    assert_eq!(models(&model.asked()), [FIRST, SECOND]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while model.hung_up() == 0 {
        assert!(Instant::now() < deadline, "the first model still writes");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Nobody can write now.
    let error = code(title(&iii, ALL_AT_THEIR_LIMIT).await);
    assert_eq!(error, "router/no_model");
    assert_eq!(models(&model.asked()), [FIRST, SECOND]);

    // A refusal is no title, and no other model is asked for one.
    let error = code(title(&iii, REFUSED).await);
    assert_eq!(error, "router/bad_answer");
    assert_eq!(models(&model.asked()), [FIRST, FIRST]);

    // A wrong call never reaches a model.
    for (id, payload) in [
        ("router::title", json!({ "text": MARKER })),
        ("router::title", json!({ "kind": "note", "text": " " })),
        (
            "router::draft",
            json!({ "kind": "note", "text": MARKER, "change": "shorter" }),
        ),
        ("router::goal-check", json!({ "goal": " ", "text": MARKER })),
    ] {
        let error = code(call(&iii, id, payload.clone()).await);
        assert_eq!(error, "router/invalid_request", "{payload}");
    }
    assert!(model.asked().is_empty());

    // A draft of a kind the caller describes itself.
    let greeting = json!({ "kind": "greeting", "text": MARKER, "instructions": "Two sentences" });
    let written = call(&iii, "router::draft", greeting).await.unwrap();
    assert_eq!(written["text"], format!("Drafted by {FIRST}"));
    assert_eq!(models(&model.asked()), [FIRST]);

    // A goal: met, not met, and an answer that is no verdict.
    let check = |text: &str| json!({ "goal": format!("All tests pass, {MARKER}"), "text": text });
    for (text, met) in [(SHOWS_THE_GOAL, true), ("Two tests still fail", false)] {
        let checked = call(&iii, "router::goal-check", check(text)).await.unwrap();
        assert_eq!(checked["met"], met, "{checked}");
        assert_eq!(checked["asks"], false, "{checked}");
        assert_eq!(checked["reason"], format!("Judged by {FIRST}"));
        assert_eq!(models(&model.asked()), [FIRST], "{text}");
    }
    let error = code(call(&iii, "router::goal-check", check(REFUSED)).await);
    assert_eq!(error, "router/bad_answer");
    assert_eq!(models(&model.asked()), [FIRST, FIRST]);

    // A kind of another worker, before and while that runs.
    let memo = json!({ "kind": "memo", "text": MARKER });
    let error = code(call(&iii, "router::draft", memo.clone()).await);
    assert_eq!(error, "router/unknown_kind");
    assert!(model.asked().is_empty());
    let notes = register_worker(&engine.url, test_init_options());
    let save = RegisterFunction::new_async(|_: Value| async { Ok::<Value, Error>(Value::Null) });
    notes.register_function(
        "notes::save",
        save.description("Save a memo.").metadata(json!({
            "title": "Save a memo",
            "writing_kind": { "id": "memo", "label": "Memo", "instructions": "Start with the date" },
        })),
    );
    // The router looks for a missing kind again after a moment.
    wait_for(&iii, "router::draft", memo, |written| {
        written["text"] == format!("Drafted by {FIRST}")
    })
    .await;
    let asked = model.asked();
    assert_eq!(models(&asked), [FIRST]);
    assert!(asked[0].to_string().contains("Start with the date"));

    // The model `small` of a plain completion.
    let small = json!({ "model": "small", "messages": [{
        "role": "user",
        "content": [{ "type": "text", "text": MARKER }],
        "timestamp": 0,
    }] });
    let answer = call(&iii, "router::complete", small.clone()).await.unwrap();
    assert_eq!(answer["model"], FIRST, "{answer}");

    // A misspelled setting is refused, not read as its default.
    let mut misspelled = settings.clone();
    misspelled["writing"] = json!({ "modell": format!("openai::{SECOND}") });
    save_settings(&iii, misspelled)
        .await
        .expect_err("invalid settings");

    // Another model, chosen while the router runs, and no small one.
    let mut chosen = settings;
    chosen["writing"] = json!({ "model": format!("openai::{SECOND}") });
    chosen["small_models"] = json!([]);
    save_settings(&iii, chosen)
        .await
        .expect("the router's settings are saved");
    let note = json!({ "kind": "note", "text": MARKER });
    wait_for(&iii, "router::title", note, |written| {
        written["model"] == format!("openai::{SECOND}")
    })
    .await;
    let error = code(call(&iii, "router::complete", small).await);
    assert_eq!(error, "router/no_model");

    notes.shutdown_async().await;
    iii.shutdown_async().await;
    let log = router.log.clone();
    drop(router);
    let logged = std::fs::read_to_string(&log).expect("the router's log");
    for line in [
        "wrote a title",
        "wrote a draft",
        "this model can't write now",
        "no usable text",
    ] {
        assert!(logged.contains(line), "{line:?} is not in {log:?}");
    }
    assert!(!logged.contains(MARKER), "the text is in {log:?}");
}
