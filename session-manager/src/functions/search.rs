//! `session::search` — find a chat by what was said in it.
//!
//! Fuzzy, word-based search over every session's title and the text of its
//! user and assistant messages (see [`crate::search`] for the matching and
//! ranking rules). Each hit names the session and, when the transcript
//! rather than the title answered, a snippet of the best message with the
//! matched words marked.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use std::collections::HashSet;

use super::Deps;
use crate::error::SessionError;
use crate::search::{PullRequestHit, Range16, Snippet};
use crate::types::{ArchivedFilter, JsonMap, SessionKind, SessionMeta, SessionStatus};

pub const FUNCTION_ID: &str = "session::search";

/// Hits returned when `limit` is omitted.
pub const DEFAULT_LIMIT: usize = 20;
/// The most hits one call returns.
pub const MAX_LIMIT: usize = 100;
/// The most parents walked to find a hit's root conversation.
pub const MAX_ROOT_DEPTH: usize = 8;

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SearchRequest {
    /// Words to look for, in any order; each may be a word's start or carry
    /// a typo. A query that is only a pull request (`#12`, `owner/repo#12`
    /// or its GitHub link) finds the chats that created it, then those that
    /// link it, then those that only write it out. A branch finds the chats
    /// that were on it at their last turn, by its name or a start or part of
    /// it. An empty query returns no hits. At most 256 characters and 16
    /// words; longer is `session/invalid_request`.
    pub query: String,
    /// Default 20, at most 100.
    pub limit: Option<usize>,
    /// Session kinds to search. Default `["user"]`.
    pub kinds: Option<Vec<SessionKind>>,
    /// When true, leave out sub-agent sessions (metadata `spawned_by`).
    pub roots: Option<bool>,
    /// Keep hits by their session's archive state. Default `any`. A
    /// session counts as archived when it or an ancestor
    /// (`parent_session_id`, else `side_chat_of`) has `metadata.archived_at`,
    /// so a hit in a sub-agent of an archived conversation is archived.
    #[serde(default)]
    pub archived: Option<ArchivedFilter>,
    /// With `archived: "exclude"`: also say how many archived sessions match,
    /// in `archived_matches`. They are searched for it, so it takes as long as
    /// `any`. Default false.
    #[serde(default)]
    pub count_archived: Option<bool>,
    /// Search only the messages this entry `origin` subset covers: an
    /// assistant message whose own `origin` holds every key with an equal
    /// value, and the person's messages it answers. The title is not
    /// searched, and each hit's `snippet.origin` echoes these keys. Absent
    /// or `{}` means no filter.
    #[serde(default)]
    pub origin: Option<JsonMap>,
    /// Who asks, where only the newest answer counts: one search box in one
    /// window, say. A newer search with the same `searcher` ends this one,
    /// which then answers `superseded`. Absent: it runs to its end.
    #[serde(default)]
    pub searcher: Option<String>,
}

/// How a hit's session belongs to its parent conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    /// Spawned by an agent (metadata `spawned_by`, what `roots: true` leaves
    /// out).
    Subagent,
    /// A side chat of a conversation (metadata `side_chat_of`).
    SideChat,
}

/// Where a hit was found. More values may follow: read one you don't know as
/// a plain hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MatchedIn {
    /// Every word is in the title.
    Title,
    /// Some or all words are in the messages.
    Content,
    /// The query names a pull request this chat created or mentions:
    /// `pull_request.source` says which.
    PullRequest,
    /// The query is this chat's branch, or a start or part of its name
    /// (`branch`).
    Branch,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SearchHit {
    pub session_id: String,
    pub title: String,
    pub status: SessionStatus,
    pub kind: SessionKind,
    /// Milliseconds since epoch.
    pub updated_at: i64,
    pub matched_in: MatchedIn,
    /// The matched words in `title`, UTF-16 code units `[start, end)`.
    pub title_ranges: Vec<Range16>,
    /// The pull request the query named, when this chat created or mentions
    /// it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<PullRequestHit>,
    /// The branch this chat's folder was on at its last turn, when the query
    /// found the chat by it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// The best-matching message, when the messages answered; for a pull
    /// request, the newest that links it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<Snippet>,
    /// The conversation this session belongs to: metadata
    /// `parent_session_id`, else `side_chat_of`; null when it has neither.
    pub parent_session_id: Option<String>,
    /// The conversation at the top of this session's tree, to group hits
    /// under: metadata `root_session_id`, else the parents walked up to
    /// eight levels, else the session itself.
    pub root_session_id: String,
    /// `subagent` when the metadata has `spawned_by`, else `side_chat` when
    /// it has `side_chat_of`; absent otherwise (a root, or a child with
    /// neither mark, whose `parent_session_id` may still be set).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relation: Option<Relation>,
    /// How many of the session's messages hold every query word as a whole
    /// word or a word's start (typo matches are not counted); absent for a
    /// hit by title or branch alone or by pull request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_count: Option<u32>,
}

fn meta_str<'a>(meta: &'a SessionMeta, key: &str) -> Option<&'a str> {
    meta.metadata
        .as_ref()?
        .get(key)?
        .as_str()
        .filter(|value| !value.is_empty())
}

/// A session's parent conversation (metadata `parent_session_id`, else
/// `side_chat_of`) and how it relates to it: `subagent` when the metadata has
/// `spawned_by` (the mark `roots: true` reads), else `side_chat` when it has
/// `side_chat_of`, else none.
pub fn parent_of(meta: &SessionMeta) -> (Option<&str>, Option<Relation>) {
    let parent = meta_str(meta, "parent_session_id").or_else(|| meta_str(meta, "side_chat_of"));
    let spawned = meta
        .metadata
        .as_ref()
        .is_some_and(|metadata| metadata.contains_key("spawned_by"));
    let relation = if spawned {
        Some(Relation::Subagent)
    } else if meta_str(meta, "side_chat_of").is_some() {
        Some(Relation::SideChat)
    } else {
        None
    };
    (parent, relation)
}

/// The conversation at the top of `meta`'s tree: its metadata
/// `root_session_id`, else the topmost session reached by walking parents
/// (`parent_of`) through `lookup`, at most [`MAX_ROOT_DEPTH`] levels, an
/// ancestor's own `root_session_id` ending the walk; a parent `lookup`
/// doesn't know (deleted) or a cycle stops it where it is.
pub fn root_of<'a>(
    meta: &'a SessionMeta,
    lookup: impl Fn(&str) -> Option<&'a SessionMeta>,
) -> String {
    if let Some(root) = meta_str(meta, "root_session_id") {
        return root.to_string();
    }
    let mut current = meta;
    let mut seen = HashSet::from([meta.session_id.as_str()]);
    for _ in 0..MAX_ROOT_DEPTH {
        let Some(parent) = parent_of(current).0.and_then(&lookup) else {
            break;
        };
        if !seen.insert(parent.session_id.as_str()) {
            break;
        }
        if let Some(root) = meta_str(parent, "root_session_id") {
            return root.to_string();
        }
        current = parent;
    }
    current.session_id.clone()
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct SearchResponse {
    /// Best first: chats that created the pull request asked for, then chats
    /// that link it; chats on the branch named; title hits; a message holding
    /// the phrase, then chats on a branch with that start or part, then a
    /// message holding every word, then looser hits; last, chats whose
    /// branch holds the query's single word. Newest first within each.
    pub results: Vec<SearchHit>,
    /// With `count_archived`: how many archived sessions match and were left
    /// out. Absent when none does.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub archived_matches: Option<usize>,
    /// A newer search of the same `searcher` ended this one: `results` is
    /// empty, and says nothing. Absent otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub superseded: bool,
}

pub async fn handle(deps: &Deps, req: SearchRequest) -> Result<SearchResponse, SessionError> {
    deps.service.search(req).await
}
