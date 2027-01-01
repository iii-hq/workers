//! Read marks: what of a conversation the person has seen, behind
//! `session::mark-read` / `session::mark-unread`.
//!
//! A root session's `metadata.read_at` (epoch ms) is how far they have seen
//! it. A turn that came to its end after that (`status` `done`, not stopped,
//! `status_since` later) is unread. The first one that ends writes the key, so
//! a conversation without it counts as read: one from before this existed
//! doesn't turn unread.

use crate::archive::is_child;
use crate::types::{SessionMeta, SessionStatus};

/// Written only by `session::mark-read`, `session::mark-unread` and the end of
/// a conversation's first turn ([`crate::reserved`]); `session::fork` drops it.
pub const READ_AT_KEY: &str = "read_at";

/// How far the person has seen the conversation.
pub fn read_at(meta: &SessionMeta) -> Option<i64> {
    meta.metadata.as_ref()?.get(READ_AT_KEY)?.as_i64()
}

/// Whether its last turn left something to read. A stopped one has nothing
/// that the person doesn't know of.
pub fn has_result(meta: &SessionMeta) -> bool {
    meta.status == SessionStatus::Done && meta.status_reason.as_deref() != Some("stopped")
}

pub fn is_unread(meta: &SessionMeta) -> bool {
    match (meta.status_since, read_at(meta)) {
        (Some(since), Some(read)) => !is_child(meta) && has_result(meta) && since > read,
        _ => false,
    }
}

/// The first result of a root conversation is one to read: put the mark right
/// before it. A later one is newer than the mark that is there.
pub fn mark_first_result(meta: &mut SessionMeta) {
    if is_child(meta) || read_at(meta).is_some() || !has_result(meta) {
        return;
    }
    if let Some(since) = meta.status_since {
        set_read_at(meta, since - 1);
    }
}

pub fn set_read_at(meta: &mut SessionMeta, at: i64) {
    meta.metadata
        .get_or_insert_with(Default::default)
        .insert(READ_AT_KEY.to_string(), at.into());
}
