//! `harness::function::resolve` — settle a `pending` call and resume the
//! parked turn (harness.md § `harness::function::resolve`). A call a hook holds
//! is settled only by the worker whose hook holds it (an approval decision); one
//! that waits for an external result takes it from any worker. Denied to in-run
//! agents. The harness itself settles through [`crate::deferred::resolve`].

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;
use crate::types::turn::HoldAnswer;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ResolveFsScope {
    #[serde(default)]
    pub grants: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct FunctionResolveRequest {
    pub session_id: String,
    /// Not looked at by `read`.
    pub turn_id: String,
    pub function_call_id: String,
    /// `deliver` (default) supplies the result; `execute` releases a
    /// hook-held call through the remaining call pipeline; `read` decides
    /// nothing and says the `answer` that stands for `hold`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// The holder's own mark of the hold this answers (approval-gate's
    /// `pending_at`). A call can be held more than once: it tells whose
    /// `answer` a later request asks for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold: Option<i64>,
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
    /// The holder whose worker [`crate::decisions::accept`] saw calling. A call another one holds
    /// by the time it is settled is not theirs. Never from the wire.
    #[serde(skip)]
    #[schemars(skip)]
    pub checked_holder: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct FunctionResolveResponse {
    /// False when the call is unknown, already done or answered, or (execute)
    /// not held or held for the person's own card. True for a held call says
    /// that the answer is recorded and will be carried out, not that the
    /// released function ended.
    pub resolved: bool,
    /// True when the turn goes on without another answer.
    pub turn_resumed: bool,
    /// With `resolved: false`: the answer that stands for the request's
    /// `hold`, given before this one. Absent when none is known: the hold ended
    /// some other way, or a later turn took the place of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<HoldAnswer>,
}

pub async fn handle(
    deps: &Deps,
    req: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    crate::decisions::accept(deps, req).await
}
