use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::config::state::snapshot;
use crate::small::testing::pipeline;
use crate::writing::title;

async fn two_models() -> Arc<ChatPipeline> {
    let providers = [
        ("near", json!("local"), "near-1"),
        ("far", json!("remote"), "far-1"),
    ];
    let entry = json!({ "small_models": ["near::default", "far::default"] });
    Arc::new(pipeline(entry, &providers).await)
}

#[tokio::test]
async fn the_lists_have_the_shape_of_the_functions() {
    let router = InProcess::new(two_models().await);
    let providers = router.call(PROVIDERS_ID, json!({}), 1_000).await.unwrap();
    assert_eq!(providers["providers"][0]["id"], "far");
    assert_eq!(providers["providers"][0]["available"], true);
    assert_eq!(providers["providers"][0]["default_model"], "far-1");
    let models = router.call(MODELS_ID, json!({}), 1_000).await.unwrap();
    assert_eq!(models["models"].as_array().unwrap().len(), 2);
    let ended = json!({ "request_id": "nobody" });
    let answer = router.call(ABORT_ID, ended, 1_000).await.unwrap();
    assert_eq!(answer, json!({ "aborted": false }));
}

/// Prevents two models paid for one title: the slow one is still running in
/// its own task when its time is up.
#[tokio::test(start_paused = true)]
async fn a_slow_completion_times_out_and_is_ended_before_the_next() {
    let pipeline = two_models().await;
    // Each model asked, and whether it was ended.
    let asked = Arc::new(Mutex::new(Vec::<(String, Arc<AtomicBool>)>::new()));
    let (inflight, seen) = (pipeline.inflight.clone(), asked.clone());
    let complete: Complete = Box::new(move |call: ChatCall| {
        let id = call.request_id.expect("an id to end it by");
        let running = inflight.reserve(&id).expect("an id of its own");
        let (model, mut seen) = (call.model, seen.lock().unwrap());
        if model == "far-1" {
            assert!(seen[0].1.load(Ordering::SeqCst), "the first one still runs");
        }
        seen.push((model.clone(), running.aborted.clone()));
        if model == "near-1" {
            tokio::spawn(async move { running.wait_for_abort(Duration::from_secs(600)).await });
            return Box::pin(std::future::pending());
        }
        let answer = json!({ "provider": "far", "model": model, "message": {
            "role": "assistant",
            "content": [{ "type": "text", "text": "{\"title\":\"Dentist call\"}" }],
            "stop_reason": "end", "provider": "far", "model": model, "timestamp": 7,
        } });
        Box::pin(async move { Ok(serde_json::from_value(answer).unwrap()) })
    });
    let config = snapshot(&pipeline.config);
    let settings = config.settings();
    let router = InProcess { pipeline, complete };

    let request = title::parse(json!({ "kind": "note", "text": "Call the dentist" })).unwrap();
    let written = title::write(
        &router,
        settings.writing.as_ref().unwrap(),
        settings.small_models.as_ref().unwrap(),
        &request,
        7,
    )
    .await
    .unwrap();
    assert_eq!(written.title, "Dentist call");
    assert_eq!(written.model, "far::far-1");
    let asked = asked.lock().unwrap();
    let asked: Vec<&str> = asked.iter().map(|(model, _)| &**model).collect();
    assert_eq!(asked, ["near-1", "far-1"]);
}
