//! `router::goal-check`: whether the end of an agent's turn shows a goal is met.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::writing::ask::{self, Ask};
use crate::writing::config::WritingConfig;
use crate::writing::error::WritingError;
use crate::writing::goal_check_prompt::{check_message, check_prompt, is_cut, read_verdict};
use crate::writing::router::Router;
use crate::writing::usage::Usage;

/// A check writes no text of a kind. No kind has this id, so only the general
/// and the scope's choice of a model count.
const NO_KIND: &str = "";
/// Instead of a yes to a goal the model saw only a part of.
const CUT_GOAL: &str = "The goal is too long to be read whole, so a part of it was not checked.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GoalCheckRequest {
    /// What has to be reached, as the person wrote it. A long one is
    /// shortened, never refused.
    #[schemars(length(min = 1))]
    pub goal: String,
    /// What the agent wrote in its last turn. Of more than 8,000 characters
    /// only the end is read, and the model is told so: a caller that cuts it
    /// itself has to leave more than that, or it looks whole.
    #[schemars(length(min = 1))]
    pub text: String,
    /// Where the chat belongs, from general to specific, such as
    /// `["project:prj_1", "repo:owner/name"]`. The person can have chosen a
    /// model for each.
    pub scope: Option<Vec<String>>,
    /// The engine adds it to a call, so it is no unknown field.
    #[schemars(skip)]
    pub _caller_worker_id: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, JsonSchema)]
pub struct GoalCheckResponse {
    /// Whether the text shows that the goal is met. `null` when the model
    /// can't tell from the text.
    pub met: Option<bool>,
    /// Whether the agent waits for an answer or a decision of the person.
    /// Another turn without it would answer in their place.
    pub asks: bool,
    /// One line of at most 200 characters, never empty: what shows that the
    /// goal is met, what is still missing, or what the text doesn't show.
    pub reason: String,
    /// The model that checked, as `provider::model`.
    pub model: String,
    /// Left out when the router reported nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// Read a call, so that a missing field is `router/invalid_request` as well.
pub fn parse(payload: Value) -> Result<GoalCheckRequest, WritingError> {
    // Not serde's message: it quotes the value, which can be the text.
    let request: GoalCheckRequest = serde_json::from_value(payload).map_err(|_| {
        WritingError::InvalidRequest(
            "expected { goal, text, scope? } and nothing else: strings, with scope a list of \
             strings"
                .into(),
        )
    })?;
    for (field, value) in [("goal", &request.goal), ("text", &request.text)] {
        if value.trim().is_empty() {
            return Err(WritingError::InvalidRequest(format!("{field} is empty")));
        }
    }
    Ok(request)
}

pub async fn run(
    router: &impl Router,
    config: &WritingConfig,
    small_models: &[String],
    request: &GoalCheckRequest,
    now_ms: i64,
) -> Result<GoalCheckResponse, WritingError> {
    // Only for the model: a style or instructions for texts could bend the
    // verdict, so the prompt gets none of them.
    let rules = config.rules(NO_KIND, request.scope.as_deref().unwrap_or_default());
    let ask = Ask {
        system_prompt: check_prompt(),
        message: check_message(&request.goal, &request.text),
    };
    let written = ask::write(router, &rules, small_models, &ask, read_verdict, now_ms).await?;
    let mut verdict = written.answer;
    if verdict.met == Some(true) && is_cut(&request.goal) {
        (verdict.met, verdict.reason) = (None, CUT_GOAL.into());
    }
    Ok(GoalCheckResponse {
        met: verdict.met,
        asks: verdict.asks,
        reason: verdict.reason,
        model: written.model,
        usage: written.usage,
    })
}

#[cfg(test)]
#[path = "goal_check_tests.rs"]
mod tests;
