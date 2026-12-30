//! `session::settle` — say that a conversation is done.
//!
//! Marks the root session with `metadata.settled` under its write lock,
//! keeping `updated_at`, so the conversation leaves the lists that ask
//! `settled: "exclude"`. Nothing of it is touched, and the next message opens
//! it again (see [`crate::settled`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::settled::SettledBy;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::settle";

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SettleRequest {
    /// A root conversation that is not archived (`session/invalid_request`
    /// otherwise; an unknown session is `session/not_found`).
    pub session_id: String,
    /// Who settles it, for whoever reads `metadata.settled.by`. It is taken as
    /// the caller says it and decides nothing here.
    #[serde(default)]
    pub by: Option<SettledBy>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SettleResponse {
    /// The session after the call.
    pub meta: SessionMeta,
    /// False when it was settled already: the first `at` and `by` stay and no
    /// event fires.
    pub changed: bool,
}

pub async fn handle(deps: &Deps, req: SettleRequest) -> Result<SettleResponse, SessionError> {
    let ((meta, changed), events) = deps.service.settle(&req.session_id, req.by).await?;
    deps.sink.publish_all(&events).await;
    Ok(SettleResponse { meta, changed })
}
