//! `harness::hook::report`: the worker of another harness says what its agent
//! is about to do, and the harness asks iii's hooks; or what it has done, and
//! the harness tells them. The worker names the moment; which hook point that is
//! stays the harness's business.

use std::time::{Duration, Instant};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ext_turn::{ExtTurnRecord, get_record, refuse_iii_session};
use super::harnesses::DESCRIBE_SUFFIX;
use crate::ask_store::{RelayCaller, is_registrant};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::hooks::HookPoint;
use crate::hooks::foreign::{CHAIN_TIMEOUT, ForeignCall};
use crate::private_form::for_the_log;

pub const ID: &str = "harness::hook::report";
pub const DESC: &str = "Internal: the worker that runs another harness asks iii's hooks about a call its \
agent is about to make, before it runs, and says with `wait_ms` how long it can wait. Answers \
{ observed, must_answer, decision?, reason? }: `decision: \"deny\"` refuses the call and `reason` says \
why. No answer approves a call, and a hook that wants it changed or held refuses it. With `moment: \
\"call_ended\"` and the call's `result` it tells them of a call that ended, while the turn's `reports` \
name that moment: it answers at once, and nothing a hook says counts. `must_answer`: \
an observer of this chat refuses when it fails, so a worker that cannot reach this function refuses \
too. The caller is checked by connection, as for harness::ask::relay.";

/// What an agent is about to do or has done, in its worker's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Moment {
    /// A call is about to run, and waits for the answer.
    CallStarting,
    /// A call ended, well or not, and the agent goes on.
    CallEnded,
}

/// What a call that ended came to, as the chat's transcript has it.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReportedResult {
    #[serde(default)]
    pub content: Vec<Value>,
    #[serde(default)]
    pub is_error: bool,
}

/// The call, named as the chat's transcript names it.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ReportedCall {
    pub id: String,
    /// `claude-code::Bash`, `github::create_issue`.
    pub function_id: String,
    #[serde(default)]
    pub arguments: Value,
}

/// The agent's own sub-agent that makes the call.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReportedSubagent {
    /// The agent's id for it.
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HookReportRequest {
    /// The chat; a sub-agent's call names the chat it works for.
    pub session_id: String,
    pub moment: Moment,
    pub call: ReportedCall,
    /// Of a call that ended.
    #[serde(default)]
    pub result: Option<ReportedResult>,
    #[serde(default)]
    pub subagent: Option<ReportedSubagent>,
    /// How long the worker can wait for the answer; at most, and by default,
    /// 50 seconds. A hook that takes longer counts as one that failed.
    #[serde(default)]
    pub wait_ms: Option<u64>,
}

/// What a hook decided. Nothing here approves a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReportDecision {
    Deny,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HookReportResponse {
    /// Whether a hook covers this chat.
    pub observed: bool,
    /// Whether one of them refuses when it fails. The worker keeps it: when
    /// it cannot ask the next time, it refuses.
    pub must_answer: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<ReportDecision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Takes no session lock: a hook may think for seconds, and a Stop must not
/// wait for it.
pub async fn handle(
    deps: &Deps,
    request: HookReportRequest,
    caller: RelayCaller,
) -> Result<HookReportResponse, HarnessError> {
    let asked = Instant::now();
    let session_id = request.session_id.as_str();
    let Some(record) = get_record(deps, session_id).await? else {
        let what = "only a harness worker's own calls are reported here";
        refuse_iii_session(deps, session_id, what).await?;
        return Err(HarnessError::rejected(
            "no_turn",
            format!("Session {session_id} has had no turn in another harness."),
            json!({ "session_id": session_id }),
        ));
    };
    // Before the engine is asked who calls: every tool call comes by here.
    let point = match request.moment {
        Moment::CallStarting => HookPoint::PreCall,
        Moment::CallEnded => HookPoint::PostCall,
    };
    let bindings = (deps.hooks).foreign_bindings(point, &record.harness, session_id);
    if bindings.is_empty() {
        return Ok(HookReportResponse::default());
    }
    check_caller(deps, &record, &caller).await?;
    let subagent = request.subagent.as_ref().map(|agent| json!(agent));
    let call = ForeignCall {
        id: &request.call.id,
        function_id: &request.call.function_id,
        arguments: &request.call.arguments,
        subagent: subagent.as_ref(),
    };
    if request.moment == Moment::CallEnded {
        let Some(result) = &request.result else {
            return Err(HarnessError::rejected(
                "no_result",
                "A call that ended is reported with its result.",
                json!({ "session_id": session_id }),
            ));
        };
        (deps.hooks).tell_foreign_call_ended(deps, &record, call, &result.content, result.is_error);
        return Ok(HookReportResponse {
            observed: true,
            ..Default::default()
        });
    }
    let must_answer = bindings.iter().any(|binding| binding.fail_closed);
    let wait = request.wait_ms.map_or(CHAIN_TIMEOUT, Duration::from_millis);
    let deadline = asked + wait.min(CHAIN_TIMEOUT);
    let reason = deps
        .hooks
        .refuse_foreign_call(deps, &record, call, deadline)
        .await;
    if let Some(reason) = &reason {
        tracing::info!(session_id, function_id = %request.call.function_id, reason = for_the_log(reason), "a hook refused a call of another harness");
    }
    Ok(HookReportResponse {
        observed: true,
        must_answer,
        decision: reason.is_some().then_some(ReportDecision::Deny),
        reason,
    })
}

/// The caller is checked by connection, as for `harness::ask::relay`: the hooks
/// see the call as one of the harness that runs the chat.
async fn check_caller(
    deps: &Deps,
    record: &ExtTurnRecord,
    caller: &RelayCaller,
) -> Result<(), HarnessError> {
    let describe = format!("{}{DESCRIBE_SUFFIX}", record.namespace);
    if is_registrant(deps, caller, &describe).await? {
        return Ok(());
    }
    Err(HarnessError::rejected(
        "not_harness_worker",
        format!("Only the worker that registers {describe} may report this chat's calls."),
        json!({ "session_id": record.session_id }),
    ))
}

#[cfg(test)]
#[path = "hook_report_tests.rs"]
mod tests;
