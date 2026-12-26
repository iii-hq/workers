//! `session::changes` — the sessions that changed since a client last looked.
//!
//! For a client that keeps a list of sessions and may have missed events: it
//! was disconnected, or asleep. It asks with the cursor it holds and gets the
//! rows that changed, instead of listing everything again.
//!
//! The worker remembers which sessions changed, not what changed in them, and
//! only in memory, for the 1,000 that changed last. When that is not enough
//! to be sure, it says `reset` rather than answering with a part.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::SessionMeta;

pub const FUNCTION_ID: &str = "session::changes";

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ChangesRequest {
    /// The `cursor` of an earlier answer. Omit it to get a first one.
    #[serde(default)]
    pub since: Option<String>,
    /// The most changed sessions worth sending (default and cap as
    /// `session::list`). When more changed, the answer is `reset`.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChangesResponse {
    /// Pass it as `since` the next time. Taken before the sessions here were
    /// read, so a change during the read comes again. Absent when the
    /// session store is one that keeps none (an older main instance).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// What changed can't be told: no `since`, one from before a restart or
    /// from too long ago, or more changes than `limit`. `sessions` and
    /// `deleted` are empty then; list the sessions again, after this call.
    pub reset: bool,
    /// Each session that was created or changed in any way (a message too),
    /// as it is now, longest ago first. Archived ones as well.
    pub sessions: Vec<SessionMeta>,
    /// Ids of sessions that are gone.
    pub deleted: Vec<String>,
}

impl ChangesResponse {
    /// The answer of a store that keeps no log.
    pub(crate) fn cannot_tell() -> Self {
        Self {
            reset: true,
            ..Self::default()
        }
    }
}

pub async fn handle(deps: &Deps, req: ChangesRequest) -> Result<ChangesResponse, SessionError> {
    deps.service.changes(req).await
}
