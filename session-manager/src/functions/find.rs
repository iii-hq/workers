//! `session::find` — the messages of one chat that can hold a text.
//!
//! What "find in this chat" needs of the part a reader has not loaded. The
//! texts are Markdown and only the reader knows what it draws of an entry, so
//! it counts and marks the places itself; this narrows a long transcript down
//! to the entries worth looking at (see [`crate::search::FindQuery`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Deps;
use super::messages_tail::TailItem;
use crate::error::SessionError;

pub const FUNCTION_ID: &str = "session::find";

/// Messages per page when `limit` is omitted.
pub const DEFAULT_LIMIT: usize = 200;
/// The most messages one page returns.
pub const MAX_LIMIT: usize = 1000;
/// Where a page ends early: its texts together, in bytes. One message longer
/// than this comes on a page of its own.
pub const MAX_PAGE_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct FindRequest {
    pub session_id: String,
    /// The text to look for, upper and lower case alike. Blank finds
    /// nothing. At most 256 characters; longer is `session/invalid_request`.
    pub query: String,
    /// Look only at what comes before this entry (exclusive): the oldest one
    /// the caller has, or the previous page's `oldest_entry_id`.
    /// `session/invalid_cursor` when the entry is not on the active path.
    pub before_entry_id: Option<String>,
    /// Messages per page. Default 200, at most 1000.
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FindResponse {
    /// User and assistant messages of the active path whose text holds every
    /// word of the query, oldest first, in the shape of
    /// `session::messages-tail` with everything but the text left out
    /// (`elided`, image data empty). A candidate, not a hit: the words may
    /// stand apart, in a link's address, or in a block the reader shows
    /// differently.
    pub messages: Vec<TailItem>,
    /// True when an older message can hold the query too.
    pub has_more: bool,
    /// The first message of this page: pass it as `before_entry_id` for the
    /// page before. Absent on an empty page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oldest_entry_id: Option<String>,
}

pub async fn handle(deps: &Deps, req: FindRequest) -> Result<FindResponse, SessionError> {
    deps.service.find(req).await
}
