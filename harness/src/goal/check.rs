//! One check: `writing::check` reads the end of a turn's reply.

use serde_json::{Value, json};

use super::record::{Checked, Goal, tail};
use crate::deps::Deps;
use crate::types::event::Usage;
use crate::types::turn::TurnRecord;

const CHECK_ID: &str = "writing::check";
/// `writing` answers within 100 seconds.
const CHECK_TIMEOUT_MS: u64 = 120_000;
/// The end of a reply that is sent. A check reads the last 8,000 characters and
/// tells the model when there was more, so it has to get more.
const SENT_CHARS: usize = 9_000;

/// The end of the turn's own reply. Its result holds text blocks only, so a
/// model's thoughts are never in it.
pub(super) fn reply(record: &TurnRecord) -> String {
    let text = match &record.result {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(result) => result.to_string(),
    };
    match text.trim() {
        "" => "(The turn ended without a reply.)".to_string(),
        text => tail(text, SENT_CHARS).to_string(),
    }
}

/// Where the chat belongs: the person can have chosen a model for it.
pub(super) async fn scope(deps: &Deps, session_id: &str) -> Vec<String> {
    let metadata = deps.session().await.metadata_of(session_id).await;
    let metadata = metadata.ok().flatten().unwrap_or_default();
    metadata
        .get("project_id")
        .and_then(Value::as_str)
        .filter(|project| !project.is_empty() && *project != crate::projects::NONE)
        .map(|project| format!("project:{project}"))
        .into_iter()
        .collect()
}

/// Ask `writing` whether `text` shows that the goal is met. `Err`: nobody
/// could check, and why. What it cost counts as the chat's.
pub(super) async fn check(
    deps: &Deps,
    goal: &Goal,
    text: &str,
    scope: &[String],
) -> Result<Checked, String> {
    let mut payload = json!({ "goal": goal.objective, "text": text });
    if !scope.is_empty() {
        payload["scope"] = json!(scope);
    }
    let call = iii_sdk::protocol::CallRequest {
        function_id: CHECK_ID.into(),
        payload,
        action: None,
        timeout_ms: Some(CHECK_TIMEOUT_MS),
    };
    let answer = match deps.iii.call(call).await {
        Ok(answer) => answer,
        Err(iii_sdk::Error::Remote { code, .. })
            if code.eq_ignore_ascii_case("function_not_found") =>
        {
            return Err("the writing worker is not running".into());
        }
        Err(iii_sdk::Error::Remote { code, .. }) if code == "writing/no_model" => {
            return Err("no model could answer".into());
        }
        Err(iii_sdk::Error::Remote { code, .. }) if code == "writing/bad_answer" => {
            return Err("the model gave no usable answer".into());
        }
        Err(error) => {
            return Err(crate::description::one_line(&error.to_string(), 200));
        }
    };
    let usage = serde_json::from_value::<Usage>(answer["usage"].clone()).ok();
    if let (Some(model), Some(usage)) = (answer["model"].as_str(), usage.as_ref()) {
        crate::usage_daily::record_check(deps, &goal.session_id, model, usage).await;
    }
    let reason = answer["reason"].as_str().unwrap_or_default();
    let reason = crate::description::one_line(reason, 300);
    // `met` has to be there, also as `null`: a missing one is no verdict.
    let met = match answer.get("met") {
        Some(Value::Null) => None,
        Some(Value::Bool(met)) => Some(*met),
        _ => return Err("the check gave no verdict".into()),
    };
    if reason.is_empty() {
        return Err("the check gave no reason".into());
    }
    let cost = usage.and_then(|usage| usage.cost_usd).unwrap_or_default();
    Ok(Checked {
        met,
        // A `writing` from before this field asks nothing.
        asks: answer["asks"] == true,
        reason,
        cost_micros: (cost * 1_000_000.0).round().max(0.0) as u64,
    })
}
