//! `session::export` — read a whole session, part by part.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ExportRequest {
    pub session_id: String,
    /// `next_cursor` of the part before; absent for the first part.
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ExportResponse {
    /// This part's records, each a line of JSON without its newline. All
    /// parts together, in order, are the chat and, one per line, its file.
    /// Text, so that nobody on the way parses a number and rounds it.
    pub lines: Vec<String>,
    /// Set while more follows; the last part ends with the `end` record.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

pub async fn handle(deps: &Deps, req: ExportRequest) -> Result<ExportResponse, SessionError> {
    deps.service.export(req).await
}
