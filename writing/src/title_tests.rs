use std::collections::VecDeque;
use std::sync::Mutex;

use super::*;

/// The router's lists, then one answer per completion.
struct Fake {
    answers: Mutex<VecDeque<Result<Value, Error>>>,
    asked: Mutex<Vec<Value>>,
    /// Each with the number of completions asked before it.
    aborted: Mutex<Vec<(usize, Value)>>,
    /// What it doesn't answer, by function id.
    down: Vec<&'static str>,
}

impl Fake {
    fn new(answers: impl IntoIterator<Item = Result<Value, Error>>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            asked: Mutex::default(),
            aborted: Mutex::default(),
            down: Vec::new(),
        }
    }

    fn asked(&self) -> Vec<String> {
        let asked = self.asked.lock().unwrap();
        asked
            .iter()
            .map(|p| p["model"].as_str().unwrap().to_string())
            .collect()
    }
}

impl Router for Fake {
    async fn call(&self, id: &str, payload: Value, _: u64) -> Result<Value, Error> {
        if id == COMPLETE_ID {
            self.asked.lock().unwrap().push(payload);
            return self.answers.lock().unwrap().pop_front().expect("an answer");
        }
        if id == ABORT_ID {
            let asked = self.asked.lock().unwrap().len();
            self.aborted.lock().unwrap().push((asked, payload));
        }
        if self.down.contains(&id) {
            return Err(remote("function_not_found"));
        }
        if id == ABORT_ID {
            return Ok(json!({ "aborted": true }));
        }
        let providers = [
            ("codex", "codex/gpt-6-luna"),
            ("claude", "claude-haiku-5-5"),
        ];
        Ok(json!({
            "providers": providers.map(|(id, model)| json!({ "id": id, "available": true,
                "configured": true, "default_model": model })),
            "models": [
                { "provider": "codex", "id": "codex/gpt-6-luna" },
                { "provider": "claude", "id": "claude-haiku-5-5" },
            ],
        }))
    }
}

fn remote(code: &str) -> Error {
    Error::Remote {
        code: code.into(),
        message: "secret text".into(),
        stacktrace: None,
    }
}

fn says(text: &str) -> Result<Value, Error> {
    Ok(json!({ "message": {
        "stop_reason": "end",
        "content": [{ "type": "thinking", "text": "{" }, { "type": "text", "text": text }],
    } }))
}

fn limit() -> Result<Value, Error> {
    Ok(
        json!({ "message": { "stop_reason": "error", "error_kind": "rate_limited",
        "error_message": "secret text", "content": [] } }),
    )
}

async fn title(router: &Fake, config: &WritingConfig) -> Result<TitleResponse, WritingError> {
    let request = parse(json!({ "kind": "capture", "text": "Call the dentist" })).unwrap();
    write(router, config, &request, 7).await
}

#[tokio::test]
async fn the_first_model_of_the_order_writes() {
    let router = Fake::new([says(r#"{"title":"Dentist call"}"#)]);
    let written = title(&router, &WritingConfig::default()).await.unwrap();
    assert_eq!(written.title, "Dentist call");
    assert_eq!(written.model, "codex::codex/gpt-6-luna");
    let asked = router.asked.lock().unwrap();
    assert_eq!(asked[0]["provider"], "codex");
    assert_eq!(asked[0]["thinking_level"], "low");
    assert!(asked[0].get("session_id").is_none());
}

#[tokio::test]
async fn a_used_up_limit_moves_on_to_the_next_model() {
    let router = Fake::new([limit(), says(r#"{"title":"Dentist call"}"#)]);
    let written = title(&router, &WritingConfig::default()).await.unwrap();
    assert_eq!(written.model, "claude::claude-haiku-5-5");
}

#[tokio::test]
async fn a_model_that_takes_too_long_is_ended_before_the_next_is_asked() {
    let router = Fake::new([Err(Error::Timeout), limit()]);
    title(&router, &WritingConfig::default()).await.unwrap_err();
    let asked = router.asked.lock().unwrap();
    let [slow, next] = asked.as_slice() else {
        panic!("two models, not {}", asked.len())
    };
    assert!(slow["request_id"].is_string());
    assert_ne!(slow["request_id"], next["request_id"]);
    // Only the slow one: the other had ended by itself.
    let aborted = router.aborted.lock().unwrap();
    assert_eq!(*aborted, [(1, json!({ "request_id": slow["request_id"] }))]);
}

#[tokio::test]
async fn a_model_that_cannot_be_ended_is_the_last_one_asked() {
    let mut router = Fake::new([Err(Error::Timeout)]);
    router.down = vec![ABORT_ID];
    let error = title(&router, &WritingConfig::default()).await.unwrap_err();
    assert_eq!(error.code(), "writing/no_model");
    assert!(format!("{error:?}").contains("couldn't be ended"));
    assert_eq!(router.asked(), ["codex/gpt-6-luna"]);
}

#[tokio::test]
async fn an_answer_cut_off_by_its_length_moves_on_too() {
    let cut = Ok(json!({ "message": { "stop_reason": "length", "content": [] } }));
    let router = Fake::new([cut, says(r#"{"title":"Dentist call"}"#)]);
    let written = title(&router, &WritingConfig::default()).await.unwrap();
    assert_eq!(written.model, "claude::claude-haiku-5-5");
}

#[tokio::test]
async fn nobody_who_can_write_is_told_apart_from_a_bad_answer() {
    let router = Fake::new([limit(), Err(remote("router/provider_unavailable"))]);
    let error = title(&router, &WritingConfig::default()).await.unwrap_err();
    assert_eq!(error.code(), "writing/no_model");
    let WritingError::NoModel(why) = error else {
        unreachable!()
    };
    assert!(why.contains("rate_limited") && why.contains("router/provider_unavailable"));
    assert!(!why.contains("secret"), "{why}");

    let router = Fake::new([says("I can't help with that."), says("{}")]);
    let error = title(&router, &WritingConfig::default()).await.unwrap_err();
    assert_eq!(error.code(), "writing/bad_answer");
    assert_eq!(router.asked(), ["codex/gpt-6-luna"; 2]);
}

#[tokio::test]
async fn a_second_answer_can_still_bring_the_title() {
    let router = Fake::new([says("Dentist"), says(r#"{"title":"Dentist call"}"#)]);
    let written = title(&router, &WritingConfig::default()).await.unwrap();
    assert_eq!(written.title, "Dentist call");
}

#[tokio::test]
async fn without_a_router_there_is_no_model() {
    let mut router = Fake::new([]);
    router.down = vec![PROVIDERS_ID, MODELS_ID];
    let error = title(&router, &WritingConfig::default()).await.unwrap_err();
    assert_eq!(error.code(), "writing/no_model");
}

#[tokio::test]
async fn a_providers_default_is_found_without_the_list_of_models() {
    let mut router = Fake::new([says(r#"{"title":"Dentist call"}"#)]);
    router.down = vec![MODELS_ID];
    let config = WritingConfig {
        model: Some("claude::default".into()),
        fallback_models: Vec::new(),
        ..WritingConfig::default()
    };
    let written = title(&router, &config).await.unwrap();
    assert_eq!(written.model, "claude::claude-haiku-5-5");
}

#[test]
fn a_wrong_call_is_named_as_one() {
    for payload in [
        json!({}),
        json!("secret text"),
        json!({ "kind": "capture" }),
        json!({ "kind": "capture", "text": ["secret text"] }),
        json!({ "kind": "capture", "text": " \n" }),
        json!({ "kind": "", "text": "x" }),
        json!({ "kind": "Two words", "text": "x" }),
    ] {
        let error = parse(payload.clone()).unwrap_err();
        assert_eq!(error.code(), "writing/invalid_request", "{payload}");
        assert!(!format!("{error:?}").contains("secret"), "{error:?}");
    }
    let unknown = json!({ "kind": "x", "text": "x", "_caller_worker_id": "w" });
    assert!(parse(unknown).is_ok());
}
