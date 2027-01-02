//! `harness::turn::report`: the worker tells the harness a turn's context
//! and its end. The end is retried until the harness answers, because the
//! harness finalizes the turn and starts the next queued message only then.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cache::SelectOption;
use crate::host::Host;

pub const REPORT_FN: &str = "harness::turn::report";
pub const REPORT_TIMEOUT_MS: u64 = 10_000;
/// The last step repeats with no deadline: a harness that restarts mid-turn
/// still gets the end when it is back.
pub const REPORT_BACKOFF: [Duration; 6] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(30),
];

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    Progress,
    Completed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    Completed,
    Cancelled,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    AuthRequired,
    AgentExited,
    AgentStalled,
    WorkerRestarted,
}

/// Tokens in the window, and the window.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct Context {
    pub used: u64,
    pub size: u64,
}

/// What became of the earlier messages of the chat that the agent was owed.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Earlier {
    /// The agent has read them, or there were none.
    Taken,
    /// The agent turned the prompt that carried them down.
    Refused,
    /// They go with the next prompt.
    Owed,
}

/// The model a turn runs on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Model {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl Model {
    /// The one picked in the agent's model option.
    pub fn picked(option: &SelectOption) -> Option<Model> {
        let id = option.current.clone().filter(|id| !id.is_empty())?;
        let name = option.values.iter().find(|(value, _)| *value == id);
        let name = name.map(|(_, name)| name.clone());
        let name = name.filter(|name| !name.is_empty() && *name != id);
        Some(Model { id, name })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Report {
    pub session_id: String,
    pub turn_id: String,
    pub kind: ReportKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<TurnOutcome>,
    /// Person-readable, and only for `failed`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<ErrorKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<Context>,
    /// For a `failed` end whose words alone don't say it may be tried
    /// again: `harness::status` answers it as the turn's `failure`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// The account the turn runs on, when it isn't the turn's: the family's
    /// built-in one (D479). The harness records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<RanOn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Model>,
    /// Absent when the agent was owed nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<Earlier>,
}

/// The account a turn runs on instead of the one it was given.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RanOn {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A failed turn's `failure { code, retryable }`, as the harness keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Failure {
    pub code: String,
    pub retryable: bool,
}

impl Report {
    pub fn progress(
        session_id: &str,
        turn_id: &str,
        context: impl Into<Option<Context>>,
    ) -> Report {
        Report {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            kind: ReportKind::Progress,
            status: None,
            reason: None,
            error_kind: None,
            context: context.into(),
            failure: None,
            account: None,
            model: None,
            earlier: None,
        }
    }

    /// `reason` is the text a person reads; pass it only for `Failed`.
    pub fn completed(
        session_id: &str,
        turn_id: &str,
        status: TurnOutcome,
        reason: Option<String>,
        error_kind: Option<ErrorKind>,
        context: Option<Context>,
    ) -> Report {
        Report {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            kind: ReportKind::Completed,
            status: Some(status),
            reason,
            error_kind,
            context,
            failure: None,
            account: None,
            model: None,
            earlier: None,
        }
    }

    /// The report with `failure`.
    pub fn failing(self, failure: Option<Failure>) -> Report {
        Report { failure, ..self }
    }

    /// The report with the account the turn runs on, when not its own.
    pub fn ran_on(self, account: Option<RanOn>) -> Report {
        Report { account, ..self }
    }

    /// The report with the model the turn runs on and what became of the
    /// earlier messages.
    pub fn telling(self, model: Option<Model>, earlier: Option<Earlier>) -> Report {
        Report {
            model,
            earlier,
            ..self
        }
    }
}

/// A stale answer means the turn is no longer the session's live one: stop
/// the agent and write nothing more for it.
#[derive(Debug, PartialEq)]
pub enum Delivery {
    Ok,
    Stale { live_turn_id: Option<String> },
}

pub fn parse_delivery(answer: &Value) -> Delivery {
    if answer["ok"] == false && answer["stale"] == true {
        Delivery::Stale {
            live_turn_id: answer["live_turn_id"].as_str().map(str::to_string),
        }
    } else {
        Delivery::Ok
    }
}

pub async fn send_once(host: &dyn Host, report: &Report) -> Result<Delivery, String> {
    let payload = serde_json::to_value(report).map_err(|e| e.to_string())?;
    let answer = host.call(REPORT_FN, payload, REPORT_TIMEOUT_MS).await?;
    Ok(parse_delivery(&answer))
}

/// Sends until the harness answers. A rejection answers `Stale` at once:
/// the harness will refuse the same report every time.
pub async fn send_until_delivered(
    host: &dyn Host,
    report: &Report,
    backoff: &[Duration],
) -> Delivery {
    let mut attempt = 0;
    loop {
        let error = match send_once(host, report).await {
            Ok(delivery) => return delivery,
            Err(error) => error,
        };
        if is_rejection(&error) {
            tracing::warn!(session_id = %report.session_id, turn_id = %report.turn_id, %error, "the harness refused a turn report");
            return Delivery::Stale { live_turn_id: None };
        }
        let wait = backoff
            .get(attempt)
            .or(backoff.last())
            .copied()
            .unwrap_or_default();
        tracing::warn!(session_id = %report.session_id, turn_id = %report.turn_id, attempt, %error, ?wait, "a turn report failed; retrying");
        tokio::time::sleep(wait).await;
        attempt += 1;
    }
}

/// The harness's rejection body is one JSON object with a `code`
/// (`HarnessError::rejected`); the SDK prefixes it with its own wording,
/// `remote error (invocation_failed): handler error: `.
fn is_rejection(error: &str) -> bool {
    error.find('{').is_some_and(|start| {
        serde_json::from_str::<Value>(&error[start..])
            .is_ok_and(|body| body.get("code").is_some_and(Value::is_string))
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_completed_report_has_the_design_shape() {
        let report = Report::completed(
            "s",
            "t",
            TurnOutcome::Failed,
            Some("x".into()),
            Some(ErrorKind::AgentExited),
            None,
        );
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            json!({"session_id":"s","turn_id":"t","kind":"completed","status":"failed","reason":"x","error_kind":"agent_exited"})
        );
    }

    #[test]
    fn progress_carries_only_the_context() {
        let report = Report::progress(
            "s",
            "t",
            Context {
                used: 10,
                size: 200_000,
            },
        );
        assert_eq!(
            serde_json::to_value(&report).unwrap(),
            json!({"session_id":"s","turn_id":"t","kind":"progress","context":{"used":10,"size":200000}})
        );
    }

    #[test]
    fn the_model_is_the_picked_one_with_its_name() {
        let option = |current: Option<&str>| SelectOption {
            id: "model".into(),
            current: current.map(str::to_string),
            values: vec![
                ("gpt-6-astra".into(), "GPT-6 Astra".into()),
                ("plain".into(), "plain".into()),
            ],
        };
        let said = |current| serde_json::to_value(Model::picked(&option(current))).unwrap();
        assert_eq!(
            said(Some("gpt-6-astra")),
            json!({"id": "gpt-6-astra", "name": "GPT-6 Astra"})
        );
        assert_eq!(said(Some("plain")), json!({"id": "plain"}));
        assert_eq!(said(Some("unlisted")), json!({"id": "unlisted"}));
        assert_eq!(said(None), Value::Null);
    }

    #[test]
    fn stale_needs_ok_false_and_stale_true() {
        assert_eq!(parse_delivery(&json!({"ok": true})), Delivery::Ok);
        assert_eq!(parse_delivery(&json!({})), Delivery::Ok);
        assert_eq!(parse_delivery(&json!({"ok": false})), Delivery::Ok);
        assert_eq!(
            parse_delivery(&json!({"ok": false, "stale": true, "live_turn_id": "t2"})),
            Delivery::Stale {
                live_turn_id: Some("t2".into())
            }
        );
        assert_eq!(
            parse_delivery(&json!({"ok": false, "stale": true})),
            Delivery::Stale { live_turn_id: None }
        );
    }
}
