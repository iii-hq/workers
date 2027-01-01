//! `session::set-meta` — update title/description/metadata.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{JsonMap, SessionMeta};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SetMetaRequest {
    pub session_id: String,
    /// New title (omit to keep the current one).
    pub title: Option<String>,
    /// New description (omit to keep the current one).
    pub description: Option<String>,
    /// New metadata object — **replaces** the stored one wholesale, except
    /// two keys whose stored value (or its absence) is kept whatever this map
    /// holds: `archived_at`, which only `session::archive` /
    /// `session::unarchive` change, and `context_kept` (what is kept in the
    /// conversation's Context), which `session::patch-meta` changes. To
    /// change some keys and leave the others as they are, use
    /// `session::patch-meta`.
    pub metadata: Option<JsonMap>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SetMetaResponse {
    pub meta: SessionMeta,
}

pub async fn handle(deps: &Deps, req: SetMetaRequest) -> Result<SetMetaResponse, SessionError> {
    let (mut resp, events) = deps.service.set_meta(req).await?;
    deps.sink.publish_all(&events).await;
    resp.meta = deps.told(resp.meta);
    Ok(resp)
}
