//! `session::list` — list sessions with pagination/ordering.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use crate::error::SessionError;
use crate::types::{ArchivedFilter, JsonMap, SessionKind, SessionMeta, SessionSize, SessionStatus};

/// Sort order for `session::list`. `archived_desc`: the session's own
/// `metadata.archived_at`, newest first, then `updated_at` newest first, then
/// id; sessions without it last. `size_desc`: the size of the session's tree
/// (`size.bytes`), largest first, then id; computed even when `include_size`
/// is false. Ties break by id, descending in every order but
/// `created_asc`. A cursor holds its last row's keys as they were: in
/// `size_desc` and `archived_desc`, pages can skip or repeat a session whose
/// size or archive date changed between calls; dedupe by id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ListOrder {
    CreatedAsc,
    CreatedDesc,
    #[default]
    UpdatedDesc,
    ArchivedDesc,
    SizeDesc,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct ListRequest {
    /// Page size. Default 50, clamped to the configured maximum. `0` with
    /// `include_totals` returns no sessions, only `totals`.
    pub limit: Option<usize>,
    /// Opaque pagination cursor from a previous response, bound to its
    /// order. With `size_desc` or `archived_desc`, pages can skip or repeat
    /// a session whose size or archive date changed between calls; dedupe by
    /// id.
    pub cursor: Option<String>,
    /// Only sessions with this status.
    pub status: Option<SessionStatus>,
    /// Only sessions whose kind is one of these. Omit for every kind; an
    /// empty list matches nothing.
    pub kinds: Option<Vec<SessionKind>>,
    /// Only sessions run by one of these harnesses (`iii`, `claude-code`…),
    /// read as `SessionMeta.harness`, else `metadata.agent`, else `iii`.
    /// Omit for every harness; an empty list matches nothing.
    pub harnesses: Option<Vec<String>>,
    /// When true, only sessions without a `spawned_by` key in metadata.
    /// Omit or set false for every session, including sub-agents.
    pub roots: Option<bool>,
    /// When false, leave out side chats (metadata `side_chat_of`), which a
    /// chat shows inside their conversation, never as list rows, so `totals`
    /// counts only rows. Omit or set true for every session.
    pub side_chats: Option<bool>,
    /// Equality filter against `SessionMeta.metadata` (tenancy):
    /// every given key must equal the stored value.
    pub metadata: Option<JsonMap>,
    /// Keep sessions by archive state. Default `any`. A session counts as
    /// archived when it or an ancestor (`parent_session_id`, else
    /// `side_chat_of`) has `metadata.archived_at`.
    pub archived: Option<ArchivedFilter>,
    /// Sort order. Default `updated_desc`.
    pub order: Option<ListOrder>,
    /// Give each listed session `size`: its tree's disk space. Only the
    /// page's trees are read, unless `order` is `size_desc` or
    /// `include_totals` is set (those read every tree the filters keep).
    pub include_size: Option<bool>,
    /// Add `totals` over the whole filtered set, not just the page.
    pub include_totals: Option<bool>,
    /// Add `changes_cursor`, for a client that keeps this list: after it was
    /// disconnected it asks `session::changes` with it instead of listing
    /// again.
    pub include_changes_cursor: Option<bool>,
}

/// One listed session: its metadata record, plus `size` when the request
/// asked `include_size`.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListedSession {
    #[serde(flatten)]
    pub meta: SessionMeta,
    /// The disk space of the session's tree (itself, its sub-agents and side
    /// chats); only with `include_size`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<SessionSize>,
}

/// Counts over every session the filters keep, whatever the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ListTotals {
    /// Sessions the filters keep.
    pub count: u64,
    /// The disk space of their trees, each session counted once; only with
    /// `include_size`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListResponse {
    pub sessions: Vec<ListedSession>,
    /// Present when more pages remain.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// Present with `include_totals`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub totals: Option<ListTotals>,
    /// With `include_changes_cursor`: `since` for `session::changes`. Taken
    /// before the sessions were read, so nothing falls in between. Absent
    /// when the session store keeps no log of changes (an older main
    /// instance).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub changes_cursor: Option<String>,
}

pub async fn handle(deps: &Deps, req: ListRequest) -> Result<ListResponse, SessionError> {
    let (resp, _) = deps.service.list(req).await?;
    Ok(resp)
}
