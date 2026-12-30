//! One text from the first model that can write it.
use std::time::Duration;

use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use crate::small::{Candidate, candidates};
use crate::writing::config::{Rules, Thinking};
use crate::writing::error::WritingError;
use crate::writing::router::{ABORT_ID, COMPLETE_ID, MODELS_ID, PROVIDERS_ID, Router, reason};
use crate::writing::usage::Usage;

/// With the last abort 100 seconds, well before a caller's own 120.
const TOTAL: Duration = Duration::from_secs(98);
const LIST_TIMEOUT_MS: u64 = 5_000;
const COMPLETE_TIMEOUT_MS: u64 = 40_000;
/// The router can end a completion once it has set it up, which can take 3 s.
const LEAST_TIME_MS: u64 = 5_000;
const ABORT_TIMEOUT_MS: u64 = 2_000;
/// Models asked for one text, when each fails before it answers.
const MAX_MODELS: usize = 6;
/// Answers read from one model.
const MAX_ANSWERS: usize = 2;
/// Most providers count a reasoning model's thinking too.
const MAX_OUTPUT_TOKENS: u64 = 8_192;

/// What the models are asked.
pub struct Ask {
    /// For the router's own records, such as `writing-title`.
    pub purpose: &'static str,
    pub system_prompt: String,
    pub message: String,
}

#[derive(Debug)]
pub struct Written {
    pub text: String,
    /// The model that wrote it, as `provider::model`.
    pub model: String,
    pub usage: Option<Usage>,
}

/// Ask the models in order until `read` finds a text in an answer.
pub async fn write(
    router: &impl Router,
    rules: &Rules,
    small_models: &[String],
    ask: &Ask,
    read: impl Fn(&str) -> Option<String> + Send + Sync,
    now_ms: i64,
) -> Result<Written, WritingError> {
    let deadline = Instant::now() + TOTAL;
    let (providers, models) = tokio::join!(
        list(router, PROVIDERS_ID, "providers"),
        list(router, MODELS_ID, "models"),
    );
    let mut failures: Vec<String> = Vec::new();
    // One failed list leaves the other as it is, and a chosen model needs neither.
    let mut or_none = |answer: Result<Vec<Value>, String>| {
        answer.unwrap_or_else(|why| {
            tracing::warn!(%why, "going on without this list");
            failures.push(why);
            Vec::new()
        })
    };
    let (providers, models) = (or_none(providers), or_none(models));
    let mut usage = Usage::default();
    for candidate in candidates(rules.model.as_deref(), small_models, &providers, &models)
        .into_iter()
        .take(MAX_MODELS)
    {
        let payload = completion(ask, rules.thinking, &candidate, now_ms);
        match ask_one(router, &candidate, payload, deadline, &read, &mut usage).await {
            Ok(text) => {
                return Ok(Written {
                    text,
                    model: candidate.to_string(),
                    usage: usage.reported(),
                });
            }
            Err(Failed::Answer(why)) => {
                return Err(WritingError::BadAnswer(format!("{candidate}: {why}")));
            }
            Err(Failed::Call(why)) => {
                tracing::warn!(model = %candidate, %why, "this model can't write now");
                failures.push(format!("{candidate}: {why}"));
            }
            Err(Failed::Running(why)) => {
                failures.push(format!("{candidate}: {why}"));
                break;
            }
        }
    }
    Err(WritingError::NoModel(if failures.is_empty() {
        "no model is set up: sign in to a provider, or choose a model in the router's settings (writing.model or small_models)"
            .into()
    } else {
        format!("no model could write now ({})", failures.join("; "))
    }))
}

enum Failed {
    /// The model gave no whole answer: the next one may.
    Call(String),
    /// It may still be writing: nobody else is asked, or both are paid for.
    Running(String),
    /// It answered, twice, without a usable text.
    Answer(String),
}

async fn ask_one(
    router: &impl Router,
    candidate: &Candidate,
    payload: Value,
    deadline: Instant,
    read: &(impl Fn(&str) -> Option<String> + Send + Sync),
    usage: &mut Usage,
) -> Result<String, Failed> {
    let mut last = String::new();
    for attempt in 1..=MAX_ANSWERS {
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout_ms = COMPLETE_TIMEOUT_MS.min(left.as_millis() as u64);
        if timeout_ms < LEAST_TIME_MS {
            return Err(Failed::Call("no time left".into()));
        }
        let answer = complete(router, payload.clone(), timeout_ms).await?;
        usage.add(&answer);
        let message = &answer["message"];
        let stop = message["stop_reason"].as_str().unwrap_or("none");
        if message.is_null() || matches!(stop, "error" | "aborted") {
            let kind = message["error_kind"].as_str().unwrap_or("unknown");
            return Err(Failed::Call(format!("the provider failed ({kind})")));
        }
        let answered = answer_text(message);
        if let Some(text) = read(&answered) {
            return Ok(text);
        }
        if stop == "length" {
            // It would run out again, but another model may not.
            return Err(Failed::Call("ran out of output tokens".into()));
        }
        // Never the answer itself: it can repeat what the person wrote.
        last = format!(
            "the answer held no usable text (stop_reason {stop}, {} characters)",
            answered.chars().count()
        );
        tracing::warn!(model = %candidate, attempt, why = %last, "no usable text");
    }
    Err(Failed::Answer(last))
}

/// One completion. The router goes on with one nobody waits for any more, and
/// the person pays for it, so a timeout ends it there too.
async fn complete(
    router: &impl Router,
    mut payload: Value,
    timeout_ms: u64,
) -> Result<Value, Failed> {
    let request_id = format!("writing-{}", Uuid::new_v4());
    payload["request_id"] = json!(request_id);
    let error = match router.call(COMPLETE_ID, payload, timeout_ms).await {
        Ok(answer) => return Ok(answer),
        Err(error) => error,
    };
    if error.code() == Some("TIMEOUT") {
        let ended = json!({ "request_id": request_id });
        let answer = router.call(ABORT_ID, ended, ABORT_TIMEOUT_MS).await;
        if !matches!(&answer, Ok(answer) if answer["aborted"] == true) {
            // The router doesn't know it: it has just ended, or is still to begin.
            let why = answer.map_or_else(|error| reason(&error), |_| "unknown request".into());
            tracing::warn!(%why, "can't end a completion that took too long");
            return Err(Failed::Running(format!(
                "took too long and couldn't be ended ({why})"
            )));
        }
    }
    Err(Failed::Call(reason(&error)))
}

fn answer_text(message: &Value) -> String {
    let blocks = message["content"].as_array().map_or(&[][..], Vec::as_slice);
    blocks
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect()
}

fn completion(ask: &Ask, thinking: Thinking, candidate: &Candidate, now_ms: i64) -> Value {
    let mut payload = json!({
        "provider": candidate.provider,
        "model": candidate.model,
        "system_prompt": ask.system_prompt,
        "messages": [{
            "role": "user",
            "content": [{ "type": "text", "text": ask.message }],
            "timestamp": now_ms,
        }],
        "max_output_tokens": MAX_OUTPUT_TOKENS,
        // The next model is a better second try than the same one, later.
        "retry_max": 1,
        "metadata": { "purpose": ask.purpose },
    });
    if let Some(level) = thinking.level() {
        payload["thinking_level"] = json!(level);
    }
    payload
}

/// One of the router's lists.
async fn list(router: &impl Router, id: &str, key: &str) -> Result<Vec<Value>, String> {
    let mut answer = router
        .call(id, json!({}), LIST_TIMEOUT_MS)
        .await
        .map_err(|error| format!("{id}: {}", reason(&error)))?;
    match answer[key].take() {
        Value::Array(rows) => Ok(rows),
        _ => Err(format!("{id}: no list in the answer")),
    }
}
