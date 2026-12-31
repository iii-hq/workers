//! `harness::function::resolve` — settle a `pending` call and resume the
//! parked turn (harness.md § `harness::function::resolve`). A call a hook holds
//! is settled only by the worker whose hook holds it (an approval decision); one
//! that waits for an external result takes it from any worker. Denied to in-run
//! agents. The harness itself settles through [`crate::deferred::resolve`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::ask_store::{RelayCaller, is_registrant};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::turn::CallState;

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ResolveFsScope {
    #[serde(default)]
    pub grants: Vec<String>,
}

/// How a held call was decided.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApprovalNote {
    /// `allow` or `deny`.
    pub decision: String,
    /// The name of the connection the decision came in by (`iii-cli:call`,
    /// `browser:…`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct FunctionResolveRequest {
    pub session_id: String,
    pub turn_id: String,
    pub function_call_id: String,
    /// How the held call was decided, for the reader of the transcript: kept
    /// as `approval` in the `origin` of the call's result entry. The model
    /// does not see it. Left out when this settles something else about the
    /// call, such as its access to a folder: the call's own decision stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<ApprovalNote>,
    /// `deliver` (default) supplies the result; `execute` releases a
    /// hook-held call through the remaining call pipeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// execute only: one-shot additional roots trusted by the caller and
    /// unioned with the session's durable filesystem grants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fs_scope: Option<ResolveFsScope>,
    // deliver only:
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ContentBlock>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_error: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
    /// The person answered the call's own card. Never from the wire: whoever
    /// else asks to run a call that waits for one says yes in their place.
    #[serde(skip)]
    #[schemars(skip)]
    pub by_card: bool,
    /// The holder whose worker [`handle`] saw calling. A call another one holds
    /// by the time it is settled is not theirs. Never from the wire.
    #[serde(skip)]
    #[schemars(skip)]
    pub checked_holder: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct FunctionResolveResponse {
    /// False when the call is unknown, already done, or (execute) not held or
    /// held for the person's own card.
    pub resolved: bool,
    /// True when this resolve re-enqueued the turn.
    pub turn_resumed: bool,
}

pub async fn handle(
    deps: &Deps,
    mut req: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    // Read under the session's lock: a holder can decide before the step that got
    // its hold has stored it. The lock is given back for the engine's answer below;
    // `deferred::resolve` takes it again and reads the call anew.
    let pending = {
        let _guard = deps.locks.guard(&req.session_id).await;
        let timeout = deps.cfg().await.session_timeout_ms;
        crate::state::get_turn_unhydrated(&deps.iii, &req.session_id, timeout)
            .await?
            .filter(|turn| turn.turn_id == req.turn_id)
            .and_then(|mut turn| turn.calls.remove(&req.function_call_id))
            .filter(|call| call.state == CallState::Pending)
            .map(|call| call.held_by)
    };
    // Not left to `resolve`: by then the call could be there, and held.
    let Some(held_by) = pending else {
        return Ok(crate::deferred::not_resolved());
    };
    if let Some(holder) = &held_by
        && !Box::pin(is_registrant(deps, &RelayCaller::current(), holder)).await?
    {
        return Err(HarnessError::rejected(
            "function.resolve_not_holder",
            format!("{holder} holds this call: only the worker that registers it may settle it."),
            json!({ "function_call_id": req.function_call_id, "held_by": holder }),
        ));
    }
    req.checked_holder = held_by;
    crate::deferred::resolve(deps, req).await
}
