//! `harness::function::resolve` — settle a `pending` call and resume the
//! parked turn (harness.md § `harness::function::resolve`). Called by the
//! harness itself (child completion) or a trusted sibling (an approval
//! decision); denied to in-run agents.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::content::ContentBlock;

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
    req: FunctionResolveRequest,
) -> Result<FunctionResolveResponse, HarnessError> {
    crate::deferred::resolve(deps, req).await
}
