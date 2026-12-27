//! `session::import` — make a session from the lines of an export.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{JsonMap, SessionMeta};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ImportRequest {
    /// Chosen by the caller, one per import. The new session's id follows
    /// from it: the same id never makes a second session, a new id always
    /// makes a new one.
    pub import_id: String,
    /// 0 for the first part, then one more each time. A later part that was
    /// taken already is answered again and changes nothing; part 0 always
    /// begins again, until the session is whole.
    #[serde(default)]
    pub part: u64,
    /// The lines `session::export` gave, in their order, unchanged. They can
    /// be cut into parts between any two.
    #[serde(default)]
    pub lines: Vec<String>,
    /// Set on the last part: nothing comes after it, so a file whose end is
    /// missing is refused instead of waited for.
    #[serde(default)]
    pub last: bool,
    /// Part 0: a title instead of the chat's own.
    pub title: Option<String>,
    /// Part 0: the harness that is to run the session, instead of the chat's
    /// own.
    pub harness: Option<String>,
    /// Part 0: metadata for the new session (its project, its folder), on top
    /// of what comes along.
    pub metadata: Option<JsonMap>,
    /// Give the import up and remove what it has written.
    #[serde(default)]
    pub cancel: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ImportResponse {
    /// The new session's id. The session exists once `meta` is set.
    pub session_id: String,
    /// The part expected next; absent when the import is over.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_part: Option<u64>,
    /// The session, once it is whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub meta: Option<SessionMeta>,
}

pub async fn handle(deps: &Deps, req: ImportRequest) -> Result<ImportResponse, SessionError> {
    let (resp, events) = deps.service.import(req).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
