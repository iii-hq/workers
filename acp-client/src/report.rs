//! `harness::turn::report`: the worker tells the harness a turn's context
//! and its end. The end is retried until the harness answers, because the
//! harness finalizes the turn and starts the next queued message only then.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::host::Host;
use crate::spend::Usage;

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
    /// For a `failed` end: the agent never got the turn's message, so the
    /// harness's retry hands it over again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undelivered: bool,
    /// The account the turn runs on, when it isn't the turn's: the family's
    /// built-in one (D479). The harness records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<RanOn>,
    /// For `completed`: what the turn used, as far as the agent says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

/// The account a turn runs on instead of the one it was given.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RanOn {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A failed turn's `failure { code, retryable, details? }`, as the harness
/// keeps it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Failure {
    pub code: String,
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<FailureDetails>,
}

/// What `llm.usage_limit` alone does not say.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FailureDetails {
    pub usage_limit: bool,
    /// When the limit resets, in unix milliseconds.
    pub resets_at_ms: u64,
}

impl Report {
    pub fn progress(session_id: &str, turn_id: &str, context: Context) -> Report {
        Report {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            kind: ReportKind::Progress,
            status: None,
            reason: None,
            error_kind: None,
            context: Some(context),
            failure: None,
            undelivered: false,
            account: None,
            usage: None,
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
            undelivered: false,
            account: None,
            usage: None,
        }
    }

    /// The report with `failure`.
    pub fn failing(self, failure: Option<Failure>) -> Report {
        Report { failure, ..self }
    }

    pub fn undelivered(self, undelivered: bool) -> Report {
        Report {
            undelivered,
            ..self
        }
    }

    /// The report with the account the turn runs on, when not its own.
    pub fn ran_on(self, account: Option<RanOn>) -> Report {
        Report { account, ..self }
    }

    /// The report with what the turn used.
    pub fn used(self, usage: Option<Usage>) -> Report {
        Report { usage, ..self }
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
