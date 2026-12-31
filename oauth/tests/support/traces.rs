//! What the engine keeps of every call, read once nothing is on its way to it any more.
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};

/// Now, as the spans count it.
pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_nanos().try_into().unwrap()
}

/// Every span as text, once each of these programs has sent one that began after `last` and ended.
///
/// A program sends its spans in the order they end. So call each of them once more after `last = now()`: when that
/// call's span is here, everything before it is too.
pub async fn after(iii: &IIIClient, last: u64, programs: &[&str]) -> String {
    let everything =
        json!({ "search_all_spans": true, "include_internal": true, "limit": 100_000 });
    let start = Instant::now();
    loop {
        let request = CallRequest::new("engine::traces::spans", everything.clone());
        let answer = iii.call(request).await.expect("the engine reads its spans");
        let spans = answer["spans"].as_array().expect("a list of spans");
        assert_eq!(
            answer["total"],
            json!(spans.len()),
            "some spans are left out"
        );
        let has_sent = |program: &str| {
            spans.iter().any(|span| {
                let is_its = span["service_name"]
                    .as_str()
                    .is_some_and(|name| name.starts_with(program));
                // One that still runs has no end yet.
                let has_ended = span["end_time_unix_nano"].as_u64() > Some(0);
                is_its && has_ended && span["start_time_unix_nano"].as_u64() > Some(last)
            })
        };
        let missing: Vec<&str> = programs
            .iter()
            .copied()
            .filter(|program| !has_sent(program))
            .collect();
        if missing.is_empty() {
            return answer.to_string();
        }
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "no span of {missing:?} arrived"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
