//! `session::sizes` — the disk space conversations take.
//!
//! Each asked session's tree (the session, its sub-agents and side chats,
//! followed through `parent_session_id` / `side_chat_of`): the logs as stored
//! and the attachment files, what deleting the tree with
//! `harness::delete-session-tree` frees. Read from the file system, never by
//! replaying a log; in bridge mode the main instance stats its own files.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionSize;

pub const FUNCTION_ID: &str = "session::sizes";

/// The most ids one call takes.
pub const MAX_IDS: usize = 500;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SizesRequest {
    /// At most 500 (`session/invalid_request` beyond).
    pub session_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SizesResponse {
    /// By session id; an unknown id is left out.
    pub sizes: BTreeMap<String, SessionSize>,
}

pub async fn handle_sizes(deps: &Deps, req: SizesRequest) -> Result<SizesResponse, SessionError> {
    deps.service.sizes(req).await
}
