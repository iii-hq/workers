//! `writing::title`: a title for any text.
use std::time::Duration;

use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use crate::config::WritingConfig;
use crate::error::WritingError;
use crate::models::{Candidate, candidates};
use crate::prompt;
use crate::router::{ABORT_ID, COMPLETE_ID, MODELS_ID, PROVIDERS_ID, Router};

/// With the last abort 100 seconds, well before a caller's own 120.
const TOTAL: Duration = Duration::from_secs(98);
const LIST_TIMEOUT_MS: u64 = 5_000;
const COMPLETE_TIMEOUT_MS: u64 = 40_000;
/// The router can end a completion once it has set it up, which can take 3 s.
const LEAST_TIME_MS: u64 = 5_000;
const ABORT_TIMEOUT_MS: u64 = 2_000;
/// Models asked for one title, when each fails before it answers.
const MAX_MODELS: usize = 6;
/// Answers read from one model.
const MAX_ANSWERS: usize = 2;
/// Most providers count a reasoning model's thinking too.
const MAX_OUTPUT_TOKENS: u64 = 8_192;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct TitleRequest {
    /// What the text is, as one short lowercase word, such as `capture`,
    /// `note` or `email`.
    #[schemars(regex(pattern = r"^[a-z][a-z0-9-]{0,39}$"))]
    pub kind: String,
    /// The text to name. A long one is shortened, never refused.
    #[schemars(length(min = 1))]
    pub text: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct TitleResponse {
    /// One line of at most 60 characters, never empty.
    pub title: String,
    /// The model that wrote it, as `provider::model`.
    pub model: String,
}

fn is_kind(kind: &str) -> bool {
    kind.len() <= 40
        && kind.starts_with(|c: char| c.is_ascii_lowercase())
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Read a call, so that a missing field is `writing/invalid_request` as well.
pub fn parse(payload: Value) -> Result<TitleRequest, WritingError> {
    // Not serde's message: it quotes the value, which can be the text.
    let request: TitleRequest = serde_json::from_value(payload).map_err(|_| {
        WritingError::InvalidRequest("expected { kind, text }, both strings".into())
    })?;
    if !is_kind(&request.kind) {
        return Err(WritingError::InvalidRequest(
            "kind must be one short lowercase word, such as \"capture\"".into(),
        ));
    }
    if request.text.trim().is_empty() {
        return Err(WritingError::InvalidRequest("text is empty".into()));
    }
    Ok(request)
}

/// Ask the models in order until one answers with a title.
pub async fn write(
    router: &impl Router,
    config: &WritingConfig,
    request: &TitleRequest,
    now_ms: i64,
) -> Result<TitleResponse, WritingError> {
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
    for candidate in candidates(config, &providers, &models)
        .into_iter()
        .take(MAX_MODELS)
    {
        let payload = completion(config, request, &candidate, now_ms);
        match ask(router, &candidate, payload, deadline).await {
            Ok(title) => {
                return Ok(TitleResponse {
                    title,
                    model: candidate.to_string(),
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
        "no model is set up: sign in to a provider, or choose a model in the Writing settings"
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
    /// It answered, twice, without a title.
    Answer(String),
}

async fn ask(
    router: &impl Router,
    candidate: &Candidate,
    payload: Value,
    deadline: Instant,
) -> Result<String, Failed> {
    let mut last = String::new();
    for attempt in 1..=MAX_ANSWERS {
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout_ms = COMPLETE_TIMEOUT_MS.min(left.as_millis() as u64);
        if timeout_ms < LEAST_TIME_MS {
            return Err(Failed::Call("no time left".into()));
        }
        let answer = complete(router, payload.clone(), timeout_ms).await?;
        let message = &answer["message"];
        let stop = message["stop_reason"].as_str().unwrap_or("none");
        if message.is_null() || matches!(stop, "error" | "aborted") {
            let kind = message["error_kind"].as_str().unwrap_or("unknown");
            return Err(Failed::Call(format!("the provider failed ({kind})")));
        }
        let text = answer_text(message);
        if let Some(title) = prompt::read_title(&text) {
            return Ok(title);
        }
        if stop == "length" {
            // It would run out again, but another model may not.
            return Err(Failed::Call("ran out of output tokens".into()));
        }
        // Never the text itself: it can repeat what the person wrote.
        last = format!(
            "the answer held no title (stop_reason {stop}, {} characters)",
            text.chars().count()
        );
        tracing::warn!(model = %candidate, attempt, why = %last, "no title");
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
        if let Err(error) = router.call(ABORT_ID, ended, ABORT_TIMEOUT_MS).await {
            let why = reason(&error);
            tracing::warn!(%why, "can't end a completion that took too long");
            return Err(Failed::Running(format!(
                "took too long and couldn't be ended ({why})"
            )));
        }
    }
    Err(Failed::Call(reason(&error)))
}

/// An error's code, without a message that could repeat the text.
fn reason(error: &Error) -> String {
    match error {
        Error::Remote { code, .. } => code.clone(),
        Error::Timeout => "timeout".into(),
        _ => "the call failed".into(),
    }
}

fn answer_text(message: &Value) -> String {
    let blocks = message["content"].as_array().map_or(&[][..], Vec::as_slice);
    blocks
        .iter()
        .filter(|block| block["type"] == "text")
        .filter_map(|block| block["text"].as_str())
        .collect()
}

fn completion(
    config: &WritingConfig,
    request: &TitleRequest,
    candidate: &Candidate,
    now_ms: i64,
) -> Value {
    let mut payload = json!({
        "provider": candidate.provider,
        "model": candidate.model,
        "system_prompt": prompt::title_prompt(&request.kind, &config.title_instructions),
        "messages": [{
            "role": "user",
            "content": [{ "type": "text", "text": prompt::title_message(&request.text) }],
            "timestamp": now_ms,
        }],
        "max_output_tokens": MAX_OUTPUT_TOKENS,
        // The next model is a better second try than the same one, later.
        "retry_max": 1,
        "metadata": { "purpose": "writing-title" },
    });
    if let Some(level) = config.thinking.level() {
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

#[cfg(test)]
#[path = "title_tests.rs"]
mod tests;
