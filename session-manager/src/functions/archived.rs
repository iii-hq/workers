//! `session::archived` — whether conversations count as archived, since when,
//! and through which root.
//!
//! The one answer to that question (the rule is in [`crate::archive`]), for
//! workers that act on it: a sub-agent or a side chat has no mark of its own.
//! It follows the parents of the asked sessions only, so it costs the same
//! however many sessions are stored.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;

pub const FUNCTION_ID: &str = "session::archived";

/// The most ids one call takes.
pub const MAX_IDS: usize = 500;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ArchivedRequest {
    /// At most 500 (`session/invalid_request` beyond).
    pub session_ids: Vec<String>,
}

/// The archive a session counts under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ArchivedBy {
    /// The session `session::archive` marked: the asked one, or the ancestor
    /// it counts as archived with.
    pub session_id: String,
    /// When (epoch ms).
    pub archived_at: i64,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ArchivedResponse {
    /// By session id: `null` when it does not count as archived, as for an
    /// unknown id. An id is left out when it or a parent could not be read.
    pub sessions: BTreeMap<String, Option<ArchivedBy>>,
}

pub async fn handle(deps: &Deps, req: ArchivedRequest) -> Result<ArchivedResponse, SessionError> {
    deps.service.archived(req).await
}
