//! The built worker on a real engine, with the real state worker, `llm-router`
//! and `provider-openai`. `tests/e2e/run-tests.sh` builds them and starts this.
#[path = "../../../llm-router/tests/support/engine_fixture.rs"]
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
    ALL_AT_THEIR_LIMIT, FIRST, FIRST_AT_ITS_LIMIT, FIRST_CUT_OFF, MARKER, Model, REFUSED, SECOND,
    SHOWS_THE_GOAL,
};
use serde_json::{Value, json};

struct Worker {
    process: Child,
    /// Everything it printed.
    log: PathBuf,
}

impl Worker {
    fn start(binary: &OsStr, engine: &Engine, log_level: &str) -> Self {
        let name = Path::new(binary).file_name().expect("a file");
        let log = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(name)
            .with_extension("log");
        let out = File::create(&log).expect("a log file");
        let process = Command::new(binary)
            .args(["--url", &engine.url])
            .current_dir(&engine.dir)
            .env("HOME", &engine.dir)
            .env("RUST_LOG", log_level)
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
        .unwrap_or_else(|| panic!("{variable} is not set, start tests/e2e/run-tests.sh"))
}

async fn call(iii: &IIIClient, id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(30_000),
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

async fn title(iii: &IIIClient, text: &str) -> Result<Value, Error> {
    let text = format!("{text}, {MARKER}");
    call(
        iii,
        "writing::title",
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
#[ignore = "needs an engine and the built workers, start tests/e2e/run-tests.sh"]
async fn titles_and_drafts_through_the_real_router() {
    let engine = spawn_engine().await.expect("an engine and a state worker");
    let model = Model::start();
    let iii = register_worker(&engine.url, test_init_options());

    let _router = Worker::start(&built("LLM_ROUTER_BIN"), &engine, "info");
    let _provider = Worker::start(&built("PROVIDER_OPENAI_BIN"), &engine, "info");
    wait_for(&iii, "router::provider::list", json!({}), |answer| {
        answer["providers"][0]["id"] == "openai"
    })
    .await;
    let openai = json!({ "api_key": "made-up", "api_url": model.url });
    let settings = json!({ "id": "llm-router", "value": { "providers": { "openai": openai } } });
    call(&iii, "configuration::set", settings)
        .await
        .expect("the router's settings are saved");
    wait_for(
        &iii,
        "provider::openai::refresh_models",
        json!({}),
        |answer| answer["count"] == 2,
    )
    .await;

    // `trace`, because the text must stay out of the logs at every level.
    let worker = Worker::start(OsStr::new(env!("CARGO_BIN_EXE_writing")), &engine, "trace");
    wait_for(&iii, "writing::kinds", json!({}), |_| true).await;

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

    // Nobody can write now.
    let error = code(title(&iii, ALL_AT_THEIR_LIMIT).await);
    assert_eq!(error, "writing/no_model");
    assert_eq!(models(&model.asked()), [FIRST, SECOND]);

    // A refusal is no title, and no other model is asked for one.
    let error = code(title(&iii, REFUSED).await);
    assert_eq!(error, "writing/bad_answer");
    assert_eq!(models(&model.asked()), [FIRST, FIRST]);

    // A wrong call never reaches a model.
    for (id, payload) in [
        ("writing::title", json!({ "text": MARKER })),
        ("writing::title", json!({ "kind": "note", "text": " " })),
        (
            "writing::draft",
            json!({ "kind": "note", "text": MARKER, "change": "shorter" }),
        ),
        ("writing::check", json!({ "goal": " ", "text": MARKER })),
    ] {
        let error = code(call(&iii, id, payload.clone()).await);
        assert_eq!(error, "writing/invalid_request", "{payload}");
    }
    assert!(model.asked().is_empty());

    // A draft of a kind the caller describes itself.
    let greeting = json!({ "kind": "greeting", "text": MARKER, "instructions": "Two sentences" });
    let written = call(&iii, "writing::draft", greeting).await.unwrap();
    assert_eq!(written["text"], format!("Drafted by {FIRST}"));
    assert_eq!(models(&model.asked()), [FIRST]);

    // A check of a goal: met, not met, and an answer that is no verdict.
    let check = |text: &str| json!({ "goal": format!("All tests pass, {MARKER}"), "text": text });
    for (text, met) in [(SHOWS_THE_GOAL, true), ("Two tests still fail", false)] {
        let checked = call(&iii, "writing::check", check(text)).await.unwrap();
        assert_eq!(checked["met"], met, "{checked}");
        assert_eq!(checked["asks"], false, "{checked}");
        assert_eq!(checked["reason"], format!("Judged by {FIRST}"));
        assert_eq!(models(&model.asked()), [FIRST], "{text}");
    }
    let error = code(call(&iii, "writing::check", check(REFUSED)).await);
    assert_eq!(error, "writing/bad_answer");
    assert_eq!(models(&model.asked()), [FIRST, FIRST]);

    // A kind of another worker, before and while that runs.
    let memo = json!({ "kind": "memo", "text": MARKER });
    let error = code(call(&iii, "writing::draft", memo.clone()).await);
    assert_eq!(error, "writing/unknown_kind");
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
    // The worker looks for a missing kind again after a moment.
    wait_for(&iii, "writing::draft", memo, |written| {
        written["text"] == format!("Drafted by {FIRST}")
    })
    .await;
    let asked = model.asked();
    assert_eq!(models(&asked), [FIRST]);
    assert!(asked[0].to_string().contains("Start with the date"));

    // Another model, chosen while the worker runs.
    let chosen = json!({ "id": "writing", "value": { "model": format!("openai::{SECOND}") } });
    call(&iii, "configuration::set", chosen)
        .await
        .expect("the worker's settings are saved");
    let note = json!({ "kind": "note", "text": MARKER });
    wait_for(&iii, "writing::title", note, |written| {
        written["model"] == format!("openai::{SECOND}")
    })
    .await;

    notes.shutdown_async().await;
    iii.shutdown_async().await;
    let log = worker.log.clone();
    drop(worker);
    let logged = std::fs::read_to_string(&log).expect("the worker's log");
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
