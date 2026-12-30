//! A made-up provider that refuses a damaged picture.

use super::*;

const DAMAGED: &str = "ZGFtYWdlZA==";
const MARKER: &str = "[picture left out";

fn stored_picture() -> Value {
    json!([{"entry_id": "e_picture", "message": {"role": "user", "timestamp": 2,
        "content": [{"type": "image", "mime": "image/png", "data": DAMAGED}]}}])
}

/// The router's answer when the provider refuses, and the request with the
/// picture still in it.
fn refusing_provider(reason: &str) -> Value {
    json!({
        "router::chat": {"ok": false, "model": "fake", "provider": "fake",
            "error": {"code": "router/provider_rejected", "kind": "permanent",
                "message": "Provider \"fake\" rejected this request.", "detail": reason}},
        "context::assemble": {
            "messages": [{"role": "user", "timestamp": 1,
                "content": [{"type": "image", "mime": "image/png", "data": DAMAGED}]}],
            "token_count": 10, "usable": 1000, "effective_max_output_tokens": 100},
    })
}

fn refusal() -> Value {
    json!({"role": "assistant", "stop_reason": "error", "error_kind": "permanent",
        "model": "fake", "provider": "fake", "timestamp": 3, "content": []})
}

/// Every content block the harness gave context assembly.
fn assembled(calls: &[(String, Value)]) -> Vec<Value> {
    calls
        .iter()
        .filter(|(function, _)| function == "context::assemble")
        .flat_map(|(_, data)| data["messages"].as_array().unwrap())
        .flat_map(|message| message["content"].as_array().unwrap())
        .cloned()
        .collect()
}

fn holds_picture(blocks: &[Value]) -> bool {
    blocks.iter().any(|block| block["data"] == DAMAGED)
}

fn holds_marker(blocks: &[Value]) -> bool {
    blocks
        .iter()
        .filter_map(|block| block["text"].as_str())
        .any(|text| text.starts_with(MARKER))
}

/// Step 1 of a turn whose provider already refused `pictures`.
async fn step_one_without(
    deps: Deps,
    pictures: crate::refused_pictures::RefusedPictures,
) -> Result<TurnStepResult, HarnessError> {
    let cfg = deps.cfg().await;
    let mut record = crate::state::get_turn(&deps.iii, "s", cfg.session_timeout_ms)
        .await
        .unwrap()
        .unwrap();
    record.refused_pictures = pictures;
    crate::state::put_turn(&deps.iii, &record, cfg.session_timeout_ms)
        .await
        .unwrap();
    step_one(deps).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_picture_is_left_out_and_the_chat_goes_on() {
    // The refusal: the same step again, not counted, with nothing failed.
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        stored_picture(),
        Some(refusal()),
        refusing_provider("messages.0.content.0.image: Could not process image"),
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().next_step, Some(2), "{turn}");
    assert!(holds_picture(&assembled(&calls)));
    assert_eq!(turn["turn_count"], 2, "the refused try is no step: {turn}");
    assert!(turn["failure"].is_null(), "{turn}");
    let pictures: crate::refused_pictures::RefusedPictures =
        serde_json::from_value(turn["refused_pictures"].clone()).unwrap();
    assert_eq!(
        (pictures.pictures.len(), pictures.retries),
        (1, 1),
        "{turn}"
    );

    // Asked again without it: answered, and the person is told.
    let (result, calls, turn) = run_on_fake_engine(
        json!({}),
        stored_picture(),
        Some(text_reply(0.1)["message"].clone()),
        json!({}),
        move |deps: Deps| step_one_without(deps, pictures),
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Completed, "{turn}");
    let blocks = assembled(&calls);
    assert!(
        holds_marker(&blocks) && !holds_picture(&blocks),
        "{blocks:?}"
    );
    assert!(turn["refused_pictures"].is_null(), "{turn}");
    let notice = calls
        .iter()
        .filter(|(function, _)| function == "session::append")
        .find(|(_, data)| data.to_string().contains(crate::refused_pictures::LEFT_OUT))
        .map(|(_, data)| data["custom"]["data"].clone())
        .expect("a notice");
    assert_eq!(notice["tone"], "warn", "{notice}");
    let said = notice["message"].as_str().unwrap();
    assert!(said.contains("Could not process image"), "{said}");
    // Who answered, also when the turn named no provider.
    assert_eq!(notice["provider"], "fake", "{notice}");

    // Later turns start without it on that model. Another model gets it, and
    // so does this one when it is sent again.
    let picture = stored_picture()[0].clone();
    let told = |model: &str| {
        let mut data = notice.clone();
        data["model"] = json!(model);
        json!({"entry_id": "e_notice", "custom": {"custom_type": "notice", "data": data}})
    };
    let mut again = picture.clone();
    again["entry_id"] = json!("e_again");
    for (case, stored, left_out, sent) in [
        ("same model", json!([picture, told("fake")]), true, false),
        ("other model", json!([picture, told("other")]), false, true),
        (
            "sent again",
            json!([picture, told("fake"), again]),
            true,
            true,
        ),
    ] {
        let (_, calls, _) = run_on_fake_engine(
            json!({}),
            stored,
            Some(text_reply(0.1)["message"].clone()),
            json!({}),
            step_one,
        )
        .await;
        let blocks = assembled(&calls);
        assert_eq!(holds_marker(&blocks), left_out, "{case}: {blocks:?}");
        assert_eq!(holds_picture(&blocks), sent, "{case}: {blocks:?}");
    }
}

/// A refusal over anything else fails the turn as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_refusal_beside_a_picture_still_fails_the_turn() {
    let (result, _, turn) = run_on_fake_engine(
        json!({}),
        stored_picture(),
        Some(refusal()),
        refusing_provider("Your credit balance is too low"),
        step_one,
    )
    .await;
    assert_eq!(result.unwrap().status, TurnStatus::Failed, "{turn}");
    assert!(turn["refused_pictures"].is_null(), "{turn}");
}
