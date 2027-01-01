//! `session::tool-output::enable-nightly-deletion` and
//! `session::tool-output::disable-nightly-deletion`: the switch of the nightly
//! pass that deletes old tool output ([`crate::nightly`]).

use iii_sdk::Caller;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::tool_output_report::{Count, FUNCTION_ID as REPORT_FN, ToEnable};
use crate::configuration::AppState;
use crate::error::SessionError;
use crate::nightly;

pub const ENABLE_FN: &str = "session::tool-output::enable-nightly-deletion";
pub const DISABLE_FN: &str = "session::tool-output::disable-nightly-deletion";

pub const ENABLE_DESCRIPTION: &str = "\
Delete old tool output in every chat in this folder each night at 03:00 UTC. This cannot be undone. \
First call session::tool-output::report and review what would go. Pass its `to_enable` object as the \
arguments within one day. These numbers describe the current count. Each night the worker deletes \
whatever qualifies then, once the transcripts together take at least 1 GiB.

A result qualifies when a compaction covered it more than 2 days ago or its chat has been idle \
for over 30 days (2 for a sub-agent). The worker keeps a note, the call and its arguments, \
messages and answers, failed steps, pictures, files and small results. Command output can go \
even if the command changed something. Chats in use or waiting for you stay intact.

The switch stays on in this folder until you disable it. Call this on the main session-manager.";

pub const DISABLE_DESCRIPTION: &str = "\
Stop nightly deletion of old tool output. A running pass stops before its next chat. \
This cannot restore deleted output. Takes no arguments. Call this on the main session-manager.";

/// The numbers of a count, as they are. They are compared whole, so that whatever
/// is sent is answered in plain words.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(transparent)]
pub struct EnableRequest(Value);

impl JsonSchema for EnableRequest {
    fn schema_name() -> String {
        "EnableRequest".into()
    }

    fn json_schema(generator: &mut schemars::r#gen::SchemaGenerator) -> schemars::schema::Schema {
        ToEnable::json_schema(generator)
    }
}

/// Takes no arguments.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct DisableRequest {}

/// The state after the call.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NightlyDeletionResponse {
    /// Whether old tool output is deleted each night.
    pub on: bool,
    /// When it was switched to that, epoch ms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub switched_at: Option<i64>,
    /// Said when it is switched on while all chats together take too little space
    /// for anything to go.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

const BELOW_FLOOR: &str = "Nothing goes while all chats together take less than 1 GiB, and by this \
count they do.";

/// Why it is not switched on with `agreed`, and how to go on. `last` is the last
/// count that can still be used.
pub(crate) fn refusal(last: Option<&Count>, agreed: &Value) -> String {
    let Some(Count {
        numbers,
        large_enough,
        ..
    }) = last
    else {
        return format!(
            "nothing was changed: the numbers have to be counted again, as there is no count of \
             the last day. Call {REPORT_FN}, which reads every chat and deletes nothing. Then call \
             {ENABLE_FN} with `to_enable` from its answer as the arguments"
        );
    };
    let unknown = if agreed.as_object().is_none_or(serde_json::Map::is_empty) {
        String::new()
    } else {
        format!(
            "these are not the numbers of a count of the last day, so the numbers have to be \
             counted again with {REPORT_FN}, or taken from the last count. "
        )
    };
    let floor = if *large_enough {
        String::new()
    } else {
        format!("{BELOW_FLOOR} ")
    };
    // In the order of the fields, the amounts first.
    let arguments = serde_json::to_string(numbers).unwrap_or_default();
    format!(
        "nothing was changed: {unknown}By the count of {}, the output of {} tool results in {} \
         chats would go, {} MB in all, and after that each night whatever is old enough by then. \
         {floor}To switch that on, call {ENABLE_FN} with these arguments: {arguments}",
        numbers.counted_at, numbers.results, numbers.chats, numbers.megabytes,
    )
}

/// Who switches it on, by what the engine put on the invocation. Nothing in the
/// payload counts.
fn check_caller() -> Result<Caller, SessionError> {
    iii_sdk::current_invocation()
        .filter(|ctx| ctx.activation.is_none())
        .filter(|ctx| {
            ctx.metadata.as_ref().is_none_or(|metadata| {
                metadata.is_object() && metadata.get("__harness_session").is_none()
            })
        })
        .and_then(|ctx| ctx.caller)
        .filter(|by| nightly::switch::has_connection(by.worker_id.as_deref()))
        .ok_or_else(|| {
            SessionError::InvalidRequest("Only a person can enable nightly deletion.".into())
        })
}

pub async fn enable(
    state: &AppState,
    EnableRequest(mut agreed): EnableRequest,
) -> Result<NightlyDeletionResponse, SessionError> {
    let by = check_caller()?;
    // Ignore this extra field when comparing counts. It cannot identify the caller.
    if let Some(arguments) = agreed.as_object_mut() {
        arguments.remove("_caller_worker_id");
    }
    switch(state, Some(&agreed), by).await
}

pub async fn disable(
    state: &AppState,
    _req: DisableRequest,
) -> Result<NightlyDeletionResponse, SessionError> {
    let by = iii_sdk::current_invocation()
        .and_then(|ctx| ctx.caller)
        .unwrap_or_default();
    switch(state, None, by).await
}

async fn switch(
    state: &AppState,
    agreed: Option<&Value>,
    by: Caller,
) -> Result<NightlyDeletionResponse, SessionError> {
    let (switch, count) = nightly::set(state, agreed, &by).await?;
    Ok(NightlyDeletionResponse {
        on: switch.as_ref().is_some_and(|switch| switch.on),
        switched_at: switch.map(|switch| switch.switched_at),
        note: count
            .filter(|count| !count.large_enough)
            .map(|_| BELOW_FLOOR.to_string()),
    })
}

#[cfg(test)]
mod tests {
    use iii_sdk::InvocationCtx;

    use super::*;
    use crate::configuration::tests::fs_state;
    use crate::nightly::switch;
    use serde_json::json;

    /// Prevents: an answer that is not the state after the call, or a caller the
    /// engine named getting lost.
    #[tokio::test]
    async fn both_answer_the_state_after_the_call() {
        let dir = tempfile::tempdir().unwrap();
        let state = fs_state(dir.path());
        let service = state.runtime.read().await.service.clone();
        // What a report answers is taken as it is, with what the engine adds.
        let report = service.report_tool_output().await.unwrap();
        let mut agreed = json!(report)["to_enable"].clone();
        agreed["_caller_worker_id"] = json!("ignored-payload-id");
        let request = serde_json::from_value(agreed).unwrap();
        let call = enable(&state, request);
        let answer = iii_sdk::scope(invocation(), call).await.unwrap();
        let stored = switch::read(dir.path()).expect("a file");
        assert_eq!(stored.worker_id.as_deref(), Some("w_1"));
        assert!(answer.on);
        assert_eq!(answer.switched_at, Some(stored.switched_at));
        assert_eq!(stored.counted, Some(report.to_enable));
        let note = answer.note.expect("there is less than 1 GiB");
        assert!(note.contains("Nothing goes"), "{note}");

        let mut stop = invocation();
        stop.function_id = DISABLE_FN.into();
        stop.metadata = Some(json!({"__harness_session": "s_1"}));
        let answer = iii_sdk::scope(stop, disable(&state, DisableRequest {}))
            .await
            .unwrap();
        assert!(!answer.on);
        assert_eq!(answer.note, None);
        assert!(!switch::is_on(Some(dir.path())));
    }

    fn invocation() -> InvocationCtx {
        InvocationCtx {
            function_id: ENABLE_FN.into(),
            invocation_id: "i_1".into(),
            caller: Some(Caller {
                worker_id: Some("w_1".into()),
                ..Caller::default()
            }),
            activation: None,
            observe_depth: 0,
            metadata: None,
            traceparent: None,
            baggage: None,
        }
    }

    /// Payload fields cannot stand in for an engine connection.
    #[tokio::test]
    async fn enabling_needs_the_invocations_connection() {
        let dir = tempfile::tempdir().unwrap();
        let state = fs_state(dir.path());
        let service = state.runtime.read().await.service.clone();
        let mut numbers = json!(service.report_tool_output().await.unwrap().to_enable);
        numbers["_caller_worker_id"] = json!("w_1");
        let missing = InvocationCtx {
            caller: None,
            ..invocation()
        };
        let unnamed = |worker_id| InvocationCtx {
            caller: Some(Caller {
                worker_id,
                worker_name: Some("console".into()),
                ..Caller::default()
            }),
            ..invocation()
        };
        for ctx in [
            None,
            Some(missing),
            Some(unnamed(None)),
            Some(unnamed(Some("  ".into()))),
        ] {
            let call = enable(&state, EnableRequest(numbers.clone()));
            let err = iii_sdk::scope(ctx, call).await.unwrap_err();
            assert!(err.to_string().contains("Only a person"));
            assert!(!dir.path().join(switch::FILE_NAME).exists());
            assert!(state.ctx.nightly.observer.lock().await.is_none());
        }
    }

    /// A conversation or observer must never turn a real count into consent.
    #[tokio::test]
    async fn only_a_person_can_enable() {
        let dir = tempfile::tempdir().unwrap();
        let state = fs_state(dir.path());
        let service = state.runtime.read().await.service.clone();
        let numbers = json!(service.report_tool_output().await.unwrap().to_enable);
        let activation = iii_sdk::protocol::Activation {
            observer_id: "o_1".into(),
            activation_id: Some("a_1".into()),
        };
        for (metadata, activation) in [
            (Some(json!({"__harness_session": "s_1"})), None),
            (Some(json!({"__harness_session": null})), None),
            (Some(json!([])), None),
            (None, Some(activation)),
        ] {
            let call = InvocationCtx {
                metadata,
                activation,
                ..invocation()
            };
            let result = iii_sdk::scope(call, enable(&state, EnableRequest(numbers.clone()))).await;
            assert!(result.unwrap_err().to_string().contains("Only a person"));
            assert!(!dir.path().join(switch::FILE_NAME).exists());
            assert!(state.ctx.nightly.observer.lock().await.is_none());
        }
    }
}
