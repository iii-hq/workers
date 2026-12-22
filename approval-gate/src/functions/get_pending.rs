//! `approval::get-pending` — read one pending record; `null` when
//! resolved or unknown.

use super::Deps;
use crate::error::ApprovalError;
use crate::pending;
use crate::types::{GetPendingRequest, GetPendingResponse, validate_id};

pub async fn handle(
    deps: &Deps,
    req: GetPendingRequest,
) -> Result<Option<GetPendingResponse>, ApprovalError> {
    validate_id("session_id", &req.session_id)?;
    validate_id("function_call_id", &req.function_call_id)?;
    // The whole arguments go only to a caller who may decide.
    if req.full_arguments {
        super::require_decider(deps, super::GET_PENDING_ID).await?;
    }
    let record = pending::get(deps.iii.as_ref(), &req.session_id, &req.function_call_id)
        .await
        .map_err(|e| ApprovalError::StateUnavailable(format!("pending record read failed: {e}")))?;
    // What a person reads comes from the gate's own copy of the call.
    Ok(record.map(|pending| GetPendingResponse {
        pending: deps.held.shown(pending, req.full_arguments),
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::pending::PENDING_SCOPE;
    use crate::testkit::{BootOpts, state_set, with_stack};

    #[tokio::test(flavor = "multi_thread")]
    async fn returns_null_for_unknown_and_the_record_when_live() {
        with_stack(BootOpts::needs_approval(), |stack| async move {
            let missing = handle(
                &stack.deps,
                GetPendingRequest {
                    session_id: "s_1".into(),
                    function_call_id: "c_1".into(),
                    full_arguments: false,
                },
            )
            .await
            .unwrap();
            assert!(missing.is_none());

            state_set(
                &stack.iii,
                PENDING_SCOPE,
                "s_1/c_1",
                json!({
                    "session_id": "s_1",
                    "turn_id": "t_1",
                    "function_call_id": "c_1",
                    "function_id": "shell::run",
                    "kind": "function",
                    "pending_at": 1,
                }),
            )
            .await;

            let found = handle(
                &stack.deps,
                GetPendingRequest {
                    session_id: "s_1".into(),
                    function_call_id: "c_1".into(),
                    full_arguments: false,
                },
            )
            .await
            .unwrap()
            .unwrap();
            assert_eq!(found.pending.function_id, "shell::run");
        })
        .await;
    }
}
