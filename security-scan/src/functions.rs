use std::sync::Arc;

use iii_sdk::{Capture, IIIClient, RegisterFunction, Source};
use schemars::{JsonSchema, schema::RootSchema};
use serde_json::{Value, json};

use crate::action::{ACTION_COMMIT_ID, ACTION_PUSH_ID};
use crate::events::{
    ActionChangedEventV1, ChangeKind, ReconciliationChangedEventV1, RunChangedEventV1,
};
use crate::{
    ActionCommitRequestV1, ActionCommitResponseV1, ActionEnqueueRequestV1, ActionExecuteResponseV1,
    ActionPushRequestV1, ActionPushResponseV1, EnqueueRequest, ExecuteResponseV1, IiiRuntime,
    SecurityScanActionReadRequestV1, SecurityScanActionReadResponseV1, SecurityScanActionRequestV1,
    SecurityScanActionResponseV1, SecurityScanAnalysisChatRequestV1,
    SecurityScanAnalysisChatResponseV1, SecurityScanCancelRequestV1, SecurityScanCancelResponseV1,
    SecurityScanExecutor, SecurityScanListRequestV1, SecurityScanListResponseV1,
    SecurityScanReadRequestV1, SecurityScanReadResponseV1, SecurityScanReconciliationRequestV1,
    SecurityScanReconciliationResponseV1, SecurityScanRequestV1, SecurityScanResponseV1,
    SecurityScanScheduleEventV1, SecurityScanScheduleResponseV1, SecurityScanService,
    TurnCompletedEventV1, TurnCompletedResponseV1,
};

pub const REQUEST_ID: &str = "security-scan::request";
pub const REQUEST_DESC: &str = "Scan a repository for security issues, report-only, at one commit. Pass an exact 40-character target_sha, or omit it to review HEAD. Duplicate repository, commit, mode and model requests return the same run id.";
pub const LIST_ID: &str = "security-scan::list";
pub const LIST_DESC: &str = "List security-scan runs as sanitized lightweight summaries, newest update first. Optional repository and status filters are applied before the bounded result limit.";
pub const READ_ID: &str = "security-scan::read";
pub const READ_DESC: &str = "Read a security-scan run and its validated report without exposing internal checkout paths or Harness session identifiers.";
pub const ANALYSIS_CHAT_ID: &str = "security-scan::analysis-chat";
pub const ANALYSIS_CHAT_DESC: &str = "Make a run's Harness review discoverable through session metadata and report whether it is available, without returning the private session identifier.";
pub const CANCEL_ID: &str = "security-scan::cancel";
pub const CANCEL_DESC: &str = "Stop an in-flight security-scan run. Queued and materializing runs are marked cancelled; analyzing runs stop the Harness turn and clean up the isolated checkout.";
pub const RECONCILIATION_ID: &str = "security-scan::reconciliation";
pub const RECONCILIATION_DESC: &str = "Read or refresh a persisted, sanitized comparison of one Harness report with separately counted Dependabot and code-scanning snapshots. Supports bounded source, severity, lifecycle, and cursor filters; never reports a combined unique total.";
pub const EXECUTE_ID: &str = "security-scan::execute";
pub const EXECUTE_DESC: &str =
    "Internal durable queue step for target materialization and read-only Harness dispatch.";
pub const TURN_COMPLETED_ID: &str = "security-scan::on-turn-completed";
/// The harness's turn-completion event, observed by [`TURN_COMPLETED_ID`].
pub const HARNESS_ON_TURN_COMPLETED_FN: &str = "harness::on-turn-completed";
pub const TURN_COMPLETED_DESC: &str =
    "Internal Harness completion doorbell that validates and checkpoints a structured report.";
pub const ON_SCHEDULE_ID: &str = "security-scan::on-schedule";
pub const ON_SCHEDULE_DESC: &str = "Internal UTC target of one cron::on-tick observer per scheduled repository. It uses the observer's metadata only to look up an operator-configured repository schedule, resolves its local Git ref at fire time, and queues the exact commit through security-scan::request.";
pub const ACTION_ID: &str = "security-scan::action";
pub const ACTION_DESC: &str = "Start an approval-gated GitHub issue or draft fix PR for one validated Harness finding. Duplicate run, finding, and action requests return the same action id.";
pub const ACTION_READ_ID: &str = "security-scan::action-read";
pub const ACTION_READ_DESC: &str = "Read a durable security-scan GitHub action without exposing internal checkout paths or Harness session identifiers.";
pub const ACTION_EXECUTE_ID: &str = "security-scan::action-execute";
pub const ACTION_EXECUTE_DESC: &str =
    "Internal durable queue step for approval-gated GitHub issue and draft PR publication.";

pub struct Deps {
    pub runtime: Arc<IiiRuntime>,
    pub service: Arc<SecurityScanService<IiiRuntime>>,
    pub executor: Arc<SecurityScanExecutor<IiiRuntime>>,
    pub action_executor: Arc<crate::action_executor::SecurityActionExecutor<IiiRuntime>>,
}

pub fn register_all(iii: &IIIClient, deps: &Arc<Deps>) {
    let current = deps.service.clone();
    iii.register_function(
        REQUEST_ID,
        RegisterFunction::new_async(move |request: SecurityScanRequestV1| {
            let service = current.clone();
            async move { service.request(request).await.map_err(Into::into) }
        })
        .description(REQUEST_DESC),
    );

    let current = deps.runtime.clone();
    iii.register_function(
        ACTION_COMMIT_ID,
        RegisterFunction::new_async(move |request: ActionCommitRequestV1| {
            let runtime = current.clone();
            async move { runtime.commit_action(request).await.map_err(Into::into) }
        })
        .description("Commit the current fix action through its checkout-bound capability.")
        .metadata(json!({ "internal": true })),
    );

    let current = deps.runtime.clone();
    iii.register_function(
        ACTION_PUSH_ID,
        RegisterFunction::new_async(move |request: ActionPushRequestV1| {
            let runtime = current.clone();
            async move { runtime.push_action(request).await.map_err(Into::into) }
        })
        .description("Push the current fix action through its checkout-bound capability.")
        .metadata(json!({ "internal": true })),
    );

    let current = deps.service.clone();
    iii.register_function(
        LIST_ID,
        RegisterFunction::new_async(move |request: SecurityScanListRequestV1| {
            let service = current.clone();
            async move { service.list(request).await.map_err(Into::into) }
        })
        .description(LIST_DESC),
    );

    let current = deps.service.clone();
    iii.register_function(
        RECONCILIATION_ID,
        RegisterFunction::new_async(move |request: SecurityScanReconciliationRequestV1| {
            let service = current.clone();
            async move { service.reconciliation(request).await.map_err(Into::into) }
        })
        .description(RECONCILIATION_DESC),
    );

    let current = deps.service.clone();
    iii.register_function(
        READ_ID,
        RegisterFunction::new_async(move |request: SecurityScanReadRequestV1| {
            let service = current.clone();
            async move { service.read(request).await.map_err(Into::into) }
        })
        .description(READ_DESC),
    );

    let current = deps.service.clone();
    iii.register_function(
        ANALYSIS_CHAT_ID,
        RegisterFunction::new_async(move |request: SecurityScanAnalysisChatRequestV1| {
            let service = current.clone();
            async move { service.analysis_chat(request).await.map_err(Into::into) }
        })
        .description(ANALYSIS_CHAT_DESC),
    );

    let current = deps.service.clone();
    iii.register_function(
        CANCEL_ID,
        RegisterFunction::new_async(move |request: SecurityScanCancelRequestV1| {
            let service = current.clone();
            async move { service.cancel(request).await.map_err(Into::into) }
        })
        .description(CANCEL_DESC),
    );

    let current = deps.service.clone();
    iii.register_function(
        ACTION_ID,
        RegisterFunction::new_async(move |request: SecurityScanActionRequestV1| {
            let service = current.clone();
            async move { service.action(request).await.map_err(Into::into) }
        })
        .description(ACTION_DESC),
    );

    let current = deps.service.clone();
    iii.register_function(
        ACTION_READ_ID,
        RegisterFunction::new_async(move |request: SecurityScanActionReadRequestV1| {
            let service = current.clone();
            async move { service.action_read(request).await.map_err(Into::into) }
        })
        .description(ACTION_READ_DESC),
    );

    let current = deps.executor.clone();
    iii.register_function(
        EXECUTE_ID,
        RegisterFunction::new_async(move |request: EnqueueRequest| {
            let executor = current.clone();
            async move { executor.execute(request).await.map_err(Into::into) }
        })
        .description(EXECUTE_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let scan_executor = deps.executor.clone();
    let action_executor = deps.action_executor.clone();
    iii.register_function(
        TURN_COMPLETED_ID,
        RegisterFunction::new_async(move |observed: ObservedEventV1<TurnCompletedEventV1>| {
            let event = observed_event(observed);
            let scan_executor = scan_executor.clone();
            let action_executor = action_executor.clone();
            async move {
                let scan = scan_executor
                    .on_turn_completed(event.clone())
                    .await
                    .map_err(iii_sdk::errors::Error::from)?;
                if scan.advanced {
                    return Ok(scan);
                }
                action_executor
                    .on_turn_completed(event)
                    .await
                    .map_err(iii_sdk::errors::Error::from)
            }
        })
        .description(TURN_COMPLETED_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );

    let current = deps.action_executor.clone();
    iii.register_function(
        ACTION_EXECUTE_ID,
        RegisterFunction::new_async(move |request: ActionEnqueueRequestV1| {
            let executor = current.clone();
            async move { executor.execute(request).await.map_err(Into::into) }
        })
        .description(ACTION_EXECUTE_DESC)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

pub struct FunctionSpec {
    pub function_id: &'static str,
    pub description: &'static str,
    pub request_schema: RootSchema,
    pub response_schema: RootSchema,
}

fn schema_of<T: JsonSchema>() -> RootSchema {
    schemars::r#gen::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<T>()
}

fn spec<Req: JsonSchema, Resp: JsonSchema>(
    function_id: &'static str,
    description: &'static str,
) -> FunctionSpec {
    FunctionSpec {
        function_id,
        description,
        request_schema: schema_of::<Req>(),
        response_schema: schema_of::<Resp>(),
    }
}

pub fn catalog() -> Vec<FunctionSpec> {
    vec![
        spec::<SecurityScanRequestV1, SecurityScanResponseV1>(REQUEST_ID, REQUEST_DESC),
        spec::<SecurityScanListRequestV1, SecurityScanListResponseV1>(LIST_ID, LIST_DESC),
        spec::<SecurityScanReconciliationRequestV1, SecurityScanReconciliationResponseV1>(
            RECONCILIATION_ID,
            RECONCILIATION_DESC,
        ),
        spec::<SecurityScanReadRequestV1, SecurityScanReadResponseV1>(READ_ID, READ_DESC),
        spec::<SecurityScanAnalysisChatRequestV1, SecurityScanAnalysisChatResponseV1>(
            ANALYSIS_CHAT_ID,
            ANALYSIS_CHAT_DESC,
        ),
        spec::<SecurityScanCancelRequestV1, SecurityScanCancelResponseV1>(CANCEL_ID, CANCEL_DESC),
        spec::<SecurityScanActionRequestV1, SecurityScanActionResponseV1>(ACTION_ID, ACTION_DESC),
        spec::<SecurityScanActionReadRequestV1, SecurityScanActionReadResponseV1>(
            ACTION_READ_ID,
            ACTION_READ_DESC,
        ),
        spec::<EnqueueRequest, ExecuteResponseV1>(EXECUTE_ID, EXECUTE_DESC),
        spec::<ObservedEventV1<TurnCompletedEventV1>, TurnCompletedResponseV1>(
            TURN_COMPLETED_ID,
            TURN_COMPLETED_DESC,
        ),
        spec::<ObservedEventV1<SecurityScanScheduleEventV1>, SecurityScanScheduleResponseV1>(
            ON_SCHEDULE_ID,
            ON_SCHEDULE_DESC,
        ),
        spec::<ActionEnqueueRequestV1, ActionExecuteResponseV1>(
            ACTION_EXECUTE_ID,
            ACTION_EXECUTE_DESC,
        ),
        spec::<ActionCommitRequestV1, ActionCommitResponseV1>(
            ACTION_COMMIT_ID,
            "Commit the current fix action through its checkout-bound capability.",
        ),
        spec::<ActionPushRequestV1, ActionPushResponseV1>(
            ACTION_PUSH_ID,
            "Push the current fix action through its checkout-bound capability.",
        ),
        spec::<RunChangedEventV1, RunChangedEventV1>(
            ChangeKind::Run.function_id(),
            ChangeKind::Run.description(),
        ),
        spec::<ReconciliationChangedEventV1, ReconciliationChangedEventV1>(
            ChangeKind::Reconciliation.function_id(),
            ChangeKind::Reconciliation.description(),
        ),
        spec::<ActionChangedEventV1, ActionChangedEventV1>(
            ChangeKind::Action.function_id(),
            ChangeKind::Action.description(),
        ),
    ]
}

/// What an observer target receives with `capture: ['output']`: the
/// activation envelope, the observed call's event as its `output`.
pub type ObservedEventV1<T> = iii_sdk::Observed<Value, T>;

/// The event an observer target was delivered. An activation without an
/// output (the observed call failed) reads as the empty event.
pub fn observed_event<T: Default>(observed: ObservedEventV1<T>) -> T {
    observed.output.unwrap_or_default()
}

/// The harness completion doorbell: every finished turn, the turn as the
/// envelope's output.
pub fn turn_completed_source() -> Source {
    Source::function(HARNESS_ON_TURN_COMPLETED_FN).capture([Capture::Output])
}

#[cfg(test)]
mod observed_tests {
    use super::*;
    use iii_sdk::{Capture, Source};
    use serde_json::Value;

    /// What iii delivers to an observer target with `capture: ['output']`.
    fn envelope(function_id: &str, output: Option<Value>) -> Value {
        let mut envelope = json!({
            "observer_id": "obs-1",
            "activation_id": "act-1",
            "function_id": function_id,
            "invocation_id": "inv-1",
            "status": "success",
            "started_at_ms": 1,
            "duration_ms": 0.5,
        });
        if let Some(output) = output {
            envelope["output"] = output;
        }
        envelope
    }

    #[test]
    fn the_turn_completed_doorbell_ships_only_the_output() {
        assert_eq!(
            turn_completed_source(),
            Source::function(HARNESS_ON_TURN_COMPLETED_FN).capture([Capture::Output])
        );
    }

    /// The turn's own status and terminal flag, never the envelope's
    /// `status: success`.
    #[test]
    fn the_turn_completed_target_reads_the_turn_from_the_envelope() {
        let observed: ObservedEventV1<TurnCompletedEventV1> = serde_json::from_value(envelope(
            HARNESS_ON_TURN_COMPLETED_FN,
            Some(json!({
                "session_id": "s1",
                "turn_id": "t1",
                "status": "failed",
                "terminal": true,
                "result_error": "boom",
            })),
        ))
        .unwrap();
        let turn = observed_event(observed);
        assert_eq!(turn.session_id, "s1");
        assert_eq!(turn.turn_id, "t1");
        assert_eq!(turn.status, "failed");
        assert!(turn.terminal);
        assert_eq!(turn.result_error.as_deref(), Some("boom"));

        let observed: ObservedEventV1<TurnCompletedEventV1> =
            serde_json::from_value(envelope(HARNESS_ON_TURN_COMPLETED_FN, None)).unwrap();
        assert_eq!(observed_event(observed), TurnCompletedEventV1::default());
    }

    /// The tick's own fields are required: they must be read from `output`,
    /// and an envelope without one must still reach the handler.
    #[test]
    fn the_schedule_target_reads_the_tick_from_the_envelope() {
        let observed: ObservedEventV1<SecurityScanScheduleEventV1> =
            serde_json::from_value(envelope(
                "cron::on-tick",
                Some(json!({
                    "expression": "0 0 3 * * *",
                    "scheduled_time": "2026-01-01T03:00:00Z",
                    "actual_time": "2026-01-01T03:00:00.010Z",
                })),
            ))
            .unwrap();
        assert_eq!(observed.output.unwrap().expression, "0 0 3 * * *");
        let observed: ObservedEventV1<SecurityScanScheduleEventV1> =
            serde_json::from_value(envelope("cron::on-tick", None)).unwrap();
        assert!(observed.output.is_none());
    }
}
