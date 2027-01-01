use iii_sdk::errors::Error;
use serde_json::json;

use super::*;
use crate::small::built_in;
use crate::writing::fake_router::{Fake, limit, remote, says};
use crate::writing::router::{ABORT_ID, MODELS_ID, PROVIDERS_ID};

async fn title(router: &Fake, config: &WritingConfig) -> Result<TitleResponse, WritingError> {
    let request = parse(json!({ "kind": "capture", "text": "Call the dentist" })).unwrap();
    write(router, config, &built_in(), &request, 7).await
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
    assert_eq!(asked[0]["retry_max"], 1);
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
    assert_eq!(error.code(), "router/no_model");
    assert!(format!("{error:?}").contains("couldn't be ended"));
    assert_eq!(router.asked(), ["codex/gpt-6-luna"]);
}

// Prevents: two models paid for one title, because the router had not begun the first.
#[tokio::test]
async fn a_model_the_router_does_not_know_yet_is_the_last_one_asked() {
    let mut router = Fake::new([Err(Error::Timeout)]);
    router.ends = false;
    let error = title(&router, &WritingConfig::default()).await.unwrap_err();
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
    assert_eq!(error.code(), "router/no_model");
    let WritingError::NoModel(why) = error else {
        unreachable!()
    };
    assert!(why.contains("rate_limited") && why.contains("router/provider_unavailable"));
    assert!(!why.contains("secret"), "{why}");

    let router = Fake::new([says("I can't help with that."), says("{}")]);
    let error = title(&router, &WritingConfig::default()).await.unwrap_err();
    assert_eq!(error.code(), "router/bad_answer");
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
    assert_eq!(error.code(), "router/no_model");
}

#[tokio::test]
async fn a_providers_default_is_found_without_the_list_of_models() {
    let mut router = Fake::new([says(r#"{"title":"Dentist call"}"#)]);
    router.down = vec![MODELS_ID];
    let config = WritingConfig {
        model: Some("claude::default".into()),
        ..WritingConfig::default()
    };
    let request = parse(json!({ "kind": "capture", "text": "Call the dentist" })).unwrap();
    let written = write(&router, &config, &[], &request, 7).await.unwrap();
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
        assert_eq!(error.code(), "router/invalid_request", "{payload}");
        assert!(!format!("{error:?}").contains("secret"), "{error:?}");
    }
    let unknown = json!({ "kind": "x", "text": "x", "_caller_worker_id": "w" });
    assert!(parse(unknown).is_ok());
}

#[tokio::test]
async fn what_was_spent_is_added_up_over_every_answer() {
    let with = |answer: Result<Value, Error>, usage: Value| -> Result<Value, Error> {
        let mut answer = answer.unwrap();
        answer["usage"] = usage;
        Ok(answer)
    };
    let failed = with(limit(), json!({ "input": 5, "cost_usd": 0.25 }));
    let mut unusable = with(says("Dentist"), json!({ "input": 10, "output": 1 }));
    unusable.as_mut().unwrap()["retried_usage"] = json!({ "input": 100, "cache_read": null });
    let used = with(
        says(r#"{"title":"Dentist call"}"#),
        json!({ "input": 10, "output": 2, "cost_usd": 0.5, "reasoning": 1 }),
    );
    let router = Fake::new([failed, unusable, used]);
    let written = title(&router, &WritingConfig::default()).await.unwrap();
    assert_eq!(
        serde_json::to_value(&written).unwrap()["usage"],
        json!({ "input": 125, "output": 3, "cost_usd": 0.75 })
    );

    let router = Fake::new([says(r#"{"title":"Dentist call"}"#)]);
    let written = title(&router, &WritingConfig::default()).await.unwrap();
    let written = serde_json::to_value(&written).unwrap();
    assert!(written.get("usage").is_none(), "{written}");
}

#[tokio::test]
async fn a_scope_and_a_shorter_limit_count_for_titles() {
    let config = WritingConfig::from_json(&json!({
        "kinds": { "title": { "max_chars": 500 }, "capture": { "max_chars": 5 } },
        "scopes": { "project:p": { "style": "No jargon", "model": "local::tiny" } },
    }))
    .unwrap();
    let long = format!(r#"{{"title":"{}"}}"#, "word ".repeat(30));
    let router = Fake::new([says(&long)]);
    let call = json!({ "kind": "capture", "text": "x", "scope": ["project:p"] });
    let written = write(&router, &config, &built_in(), &parse(call).unwrap(), 7)
        .await
        .unwrap();
    assert_eq!(written.model, "local::tiny");
    let length = written.title.chars().count();
    assert!((50..=60).contains(&length), "{length}");
    let asked = router.asked.lock().unwrap();
    let system = asked[0]["system_prompt"].as_str().unwrap();
    assert!(system.ends_with("No jargon"));
}

#[tokio::test]
async fn a_previous_title_is_sent_along_with_the_conversation() {
    let router = Fake::new([says(r#"{"title":"Old"}"#)]);
    let call = json!({ "kind": "chat", "text": "USER: hi", "previous_title": "Old" });
    let written = write(
        &router,
        &WritingConfig::default(),
        &built_in(),
        &parse(call).unwrap(),
        7,
    )
    .await
    .unwrap();
    assert_eq!(written.title, "Old");
    let asked = router.asked.lock().unwrap();
    let system = asked[0]["system_prompt"].as_str().unwrap();
    assert!(system.contains(r#"The previous title was "Old"."#));
}
