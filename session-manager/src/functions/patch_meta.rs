//! `session::patch-meta` — merge title/description/metadata keys on the server.
//!
//! `session::set-meta` replaces the whole metadata map (all but the keys of
//! `crate::stored_keys`), so two writers that each read, change one key and
//! write back lose one another's change. A patch names only the keys it
//! changes: each key in `set` is replaced whole, each key in `unset` is
//! removed, each key in `set_new` is written only where the session has none,
//! and every other key stays as stored. The merge runs under the session's
//! write lock, so concurrent patches of different keys all land, and of two
//! writers of one `set_new` key the first one's value holds.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{JsonMap, SessionMeta};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct PatchMetaRequest {
    pub session_id: String,
    /// New title (omit to keep the current one).
    pub title: Option<String>,
    /// New description (omit to keep the current one).
    pub description: Option<String>,
    /// Top-level metadata keys to write; each value replaces that key whole.
    /// Keys not named here or in `unset` are left as stored.
    pub set: Option<JsonMap>,
    /// Top-level metadata keys to write only where the stored metadata does
    /// not have them; one it has stays as it is. `meta` in the answer says
    /// what holds. A key named here and in `set` or `unset` is refused
    /// (`session/invalid_request`), and so is `archived_at`.
    pub set_new: Option<JsonMap>,
    /// Top-level metadata keys to remove. A key named in both `set` and
    /// `unset` is refused (`session/invalid_request`), and so is
    /// `archived_at` in either: only `session::archive` and
    /// `session::unarchive` write it.
    pub unset: Option<Vec<String>>,
    /// Bump `updated_at` (default true, as `session::set-meta` does). `false`
    /// keeps it as it is, for writes that are not activity (a conversation
    /// moved into a project) and must not re-order lists sorted by it; the
    /// write and its `session::on-meta-updated` happen all the same.
    pub touch: Option<bool>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PatchMetaResponse {
    /// The session after the merge.
    pub meta: SessionMeta,
}

pub async fn handle(deps: &Deps, req: PatchMetaRequest) -> Result<PatchMetaResponse, SessionError> {
    let (resp, events) = deps.service.patch_meta(req).await?;
    deps.sink.publish_all(&events).await;
    Ok(resp)
}
