use iii_sdk::errors::Error;
use serde_json::json;

use super::*;
use crate::fake_router::{Fake, limit, says};

const MET: &str = r#"{"reason": "The output shows 12 passed", "met": true, "asks": false}"#;
const CLAIM: &str = "Done, all tests pass. secret text";

async fn check(router: &Fake, config: Value) -> Result<CheckResponse, WritingError> {
    let config = WritingConfig::from_json(&config).unwrap();
    let call = json!({ "goal": "All tests pass", "text": CLAIM, "scope": ["project:p"] });
    run(router, &config, &parse(call).unwrap(), 7).await
}

#[tokio::test]
async fn a_check_answers_what_the_model_decided() {
    for (said, met) in [
        (MET, json!(true)),
        (
            r#"{"reason": "No page yet", "met": false, "asks": false}"#,
            json!(false),
        ),
        (
            r#"{"reason": "No output", "met": null, "asks": false}"#,
            Value::Null,
        ),
    ] {
        let checked = check(&Fake::new([says(said)]), json!({})).await.unwrap();
        assert_eq!(checked.model, "codex::codex/gpt-6-luna");
        let checked = serde_json::to_value(&checked).unwrap();
        // Also `null` is sent: left out, a caller couldn't read it.
        assert_eq!(checked.get("met"), Some(&met));
        assert_eq!(checked["asks"], false);
        assert!(checked.get("usage").is_none(), "{checked}");
    }
}

/// Prevents a goal that counts as met because a model talked about it.
#[tokio::test]
async fn prose_is_asked_again_and_then_a_bad_answer() {
    let prose = format!("Looks good to me: {MET}");
    let router = Fake::new([says(&prose), says(MET)]);
    let checked = check(&router, json!({})).await.unwrap();
    assert_eq!(checked.met, Some(true));
    assert_eq!(router.asked(), ["codex/gpt-6-luna"; 2]);

    let router = Fake::new([says(&prose), says("Yes, it is met.")]);
    let error = check(&router, json!({})).await.unwrap_err();
    assert_eq!(error.code(), "writing/bad_answer");
    assert!(!format!("{error:?}").contains("Looks good"), "{error:?}");
}

#[tokio::test]
async fn the_models_are_tried_as_for_a_title() {
    let mut used = says(MET).unwrap();
    used["usage"] = json!({ "input": 10, "output": 2 });
    let router = Fake::new([Err(Error::Timeout), Ok(used)]);
    let checked = check(&router, json!({})).await.unwrap();
    assert_eq!(checked.model, "claude::claude-haiku-5-5");
    assert_eq!(checked.usage.unwrap().input, Some(10));
    assert_eq!(router.aborted.lock().unwrap().len(), 1);

    let router = Fake::new([limit(), limit()]);
    let error = check(&router, json!({})).await.unwrap_err();
    assert_eq!(error.code(), "writing/no_model");
    assert!(!format!("{error:?}").contains("secret"), "{error:?}");
}

/// Prevents a goal that counts as met with a part of it unread.
#[tokio::test]
async fn a_goal_that_was_cut_is_never_met() {
    for (chars, met) in [(8_000, Some(true)), (8_001, None)] {
        let call = json!({ "goal": "x".repeat(chars), "text": CLAIM });
        let router = Fake::new([says(MET)]);
        let config = WritingConfig::default();
        let checked = run(&router, &config, &parse(call).unwrap(), 7).await;
        let checked = checked.unwrap();
        assert_eq!(checked.met, met, "{chars}");
        assert_eq!(checked.reason == CUT_GOAL, met.is_none(), "{chars}");
    }
}

/// Prevents a style such as "always positive" from bending the verdict.
#[tokio::test]
async fn only_the_choice_of_a_model_counts_of_the_settings() {
    let own = json!({ "instructions": "OWN", "template": "OWN", "model": "local::titles" });
    let config = json!({
        "model": "local::general",
        "style": "OWN",
        "title_instructions": "OWN",
        "kinds": { "title": own, "chat": own },
        "scopes": { "project:p": {
            "model": "local::here",
            "thinking": "high",
            "style": "OWN",
            "kinds": { "title": own },
        } },
    });
    let router = Fake::new([says(MET)]);
    let checked = check(&router, config).await.unwrap();
    assert_eq!(checked.model, "local::here");
    let asked = router.asked.lock().unwrap();
    assert_eq!(asked[0]["thinking_level"], "high");
    assert_eq!(asked[0]["metadata"]["purpose"], "writing-check");
    assert!(!asked[0].to_string().contains("OWN"));
}

/// Prevents an agent's words from standing where the model takes its orders.
#[tokio::test]
async fn the_goal_and_the_text_are_only_in_the_message() {
    let router = Fake::new([says(MET)]);
    check(&router, json!({})).await.unwrap();
    let asked = router.asked.lock().unwrap();
    let system = asked[0]["system_prompt"].as_str().unwrap();
    assert!(!system.contains(CLAIM) && !system.contains("All tests pass"));
    let message = asked[0]["messages"][0]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(message.contains(CLAIM) && message.contains("All tests pass"));
}

#[test]
fn a_wrong_call_is_named_as_one() {
    for payload in [
        json!({}),
        json!("secret text"),
        json!({ "goal": "x" }),
        json!({ "text": "x" }),
        json!({ "goal": " \n", "text": "x" }),
        json!({ "goal": "x", "text": "" }),
        json!({ "goal": "x", "text": ["secret text"] }),
        json!({ "goal": "x", "text": "x", "scope": "secret text" }),
        json!({ "goal": "x", "text": "x", "instructions": "secret text" }),
    ] {
        let error = parse(payload.clone()).unwrap_err();
        assert_eq!(error.code(), "writing/invalid_request", "{payload}");
        assert!(!format!("{error:?}").contains("secret"), "{error:?}");
    }
    // Prevents that every call through the engine is refused: it adds this.
    let call = json!({ "goal": "x", "text": "x", "_caller_worker_id": "w" });
    assert!(parse(call).is_ok());
}
