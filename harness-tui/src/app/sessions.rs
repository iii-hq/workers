//! The conversation list and the live turn status of every session.
//!
//! Rows come only from confirmed sources: `session::list` replies (user
//! sessions) and the user root sessions this TUI created itself. A status
//! event records the session's live status whatever the session is (a
//! sub-agent, an automation, a conversation another client started) and
//! never makes a row by itself: for a session without one it only asks for
//! the list to be read again.

use std::collections::{HashMap, HashSet};

use crate::model::SessionMeta;

/// The last status event of a session, and when it arrived.
#[derive(Debug)]
struct LiveStatus {
    status: String,
    reason: Option<String>,
    epoch: u64,
}

#[derive(Debug, Default)]
pub(crate) struct SessionBook {
    /// Confirmed rows, newest first.
    rows: Vec<SessionMeta>,
    /// Live status by session id, listed or not.
    live: HashMap<String, LiveStatus>,
    /// Bumped by every status event; a list read captures it when issued.
    epoch: u64,
    /// User root sessions this TUI created: a status event may make their
    /// row before a list read has seen them.
    own: HashSet<String>,
    /// Deleted while this TUI ran: no read that started earlier brings them
    /// back.
    deleted: HashSet<String>,
}

impl SessionBook {
    pub(crate) fn rows(&self) -> &[SessionMeta] {
        &self.rows
    }

    pub(crate) fn rows_mut(&mut self) -> &mut [SessionMeta] {
        &mut self.rows
    }

    pub(crate) fn row(&self, session_id: &str) -> Option<&SessionMeta> {
        self.rows.iter().find(|s| s.session_id == session_id)
    }

    /// The epoch a `session::list` read captures when it goes out.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    /// This TUI created the session: a user root conversation.
    pub(crate) fn created(&mut self, session_id: &str) {
        self.own.insert(session_id.to_string());
    }

    /// A status event. True when the session has no row, so the list should
    /// be read again to learn whether it is a conversation to show.
    pub(crate) fn status_event(
        &mut self,
        session_id: &str,
        status: &str,
        reason: Option<String>,
        now_ms: u64,
    ) -> bool {
        self.epoch += 1;
        self.live.insert(
            session_id.to_string(),
            LiveStatus {
                status: status.to_string(),
                reason: reason.clone(),
                epoch: self.epoch,
            },
        );
        if self.deleted.contains(session_id) {
            return false;
        }
        if let Some(i) = self.rows.iter().position(|s| s.session_id == session_id) {
            let mut meta = self.rows.remove(i);
            meta.status = status.to_string();
            meta.status_reason = reason;
            meta.updated_at = now_ms;
            self.rows.insert(0, meta);
            return false;
        }
        if self.own.contains(session_id) {
            self.rows.insert(
                0,
                SessionMeta {
                    session_id: session_id.to_string(),
                    status: status.to_string(),
                    status_reason: reason,
                    updated_at: now_ms,
                    ..SessionMeta::default()
                },
            );
        }
        true
    }

    /// Deleted while this TUI ran: late answers for it are dropped.
    pub(crate) fn is_deleted(&self, session_id: &str) -> bool {
        self.deleted.contains(session_id)
    }

    pub(crate) fn remove(&mut self, session_id: &str) {
        self.rows.retain(|s| s.session_id != session_id);
        self.deleted.insert(session_id.to_string());
    }

    /// A `session::list` reply issued at `epoch`. It predates any status
    /// event newer than the read: a row it lists takes that newer status from
    /// the live map, and a confirmed row it omits but that had such an event
    /// started after the read, so it stays (unless deleted). Other omitted
    /// rows go, as the reply says; sessions seen only through status events
    /// never become rows here.
    pub(crate) fn list_reply(&mut self, fresh: Vec<SessionMeta>, epoch: u64) {
        let newer_than_read = |id: &str| self.live.get(id).filter(|l| l.epoch > epoch);
        let mut fresh: Vec<SessionMeta> = fresh
            .into_iter()
            .filter(|s| !self.deleted.contains(&s.session_id))
            .collect();
        for meta in &mut fresh {
            if let Some(live) = newer_than_read(&meta.session_id) {
                meta.status.clone_from(&live.status);
                meta.status_reason.clone_from(&live.reason);
            }
        }
        // Newest first, as a status event already placed them.
        let mut rows: Vec<SessionMeta> = self
            .rows
            .iter()
            .filter(|h| {
                newer_than_read(&h.session_id).is_some()
                    && !fresh.iter().any(|f| f.session_id == h.session_id)
            })
            .cloned()
            .collect();
        rows.extend(fresh);
        self.rows = rows;
    }

    /// The session's turn status, listed or not: its row's, else the last
    /// status event's.
    pub(crate) fn status(&self, session_id: &str) -> Option<&str> {
        match self.row(session_id) {
            Some(meta) => Some(meta.status.as_str()),
            None => self.live.get(session_id).map(|l| l.status.as_str()),
        }
    }

    pub(crate) fn reason(&self, session_id: &str) -> Option<&str> {
        match self.row(session_id) {
            Some(meta) => meta.status_reason.as_deref(),
            None => self.live.get(session_id).and_then(|l| l.reason.as_deref()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SessionBook;
    use crate::model::SessionMeta;

    fn meta(session_id: &str, status: &str) -> SessionMeta {
        SessionMeta {
            session_id: session_id.to_string(),
            status: status.to_string(),
            ..SessionMeta::default()
        }
    }

    fn ids(book: &SessionBook) -> Vec<&str> {
        book.rows().iter().map(|s| s.session_id.as_str()).collect()
    }

    #[test]
    fn a_session_seen_only_through_status_events_never_becomes_a_row() {
        let mut book = SessionBook::default();
        book.list_reply(vec![meta("a", "idle")], book.epoch());
        // A child or automation session reports working during a list read.
        let read = book.epoch();
        let refresh = book.status_event("child", "working", None, 1);
        book.list_reply(vec![meta("a", "idle")], read);
        assert_eq!(
            (refresh, ids(&book), book.status("child")),
            (true, vec!["a"], Some("working"))
        );
    }

    #[test]
    fn a_confirmed_session_that_starts_working_after_a_read_is_retained() {
        let mut book = SessionBook::default();
        book.created("mine");
        book.list_reply(vec![meta("a", "idle")], book.epoch());
        let read = book.epoch();
        // Its own conversation starts while a read that missed it runs.
        book.status_event("mine", "working", None, 1);
        book.list_reply(vec![meta("a", "idle")], read);
        assert_eq!(
            (ids(&book), book.status("mine")),
            (vec!["mine", "a"], Some("working"))
        );
    }

    #[test]
    fn a_listed_session_keeps_a_status_newer_than_the_read() {
        let mut book = SessionBook::default();
        book.list_reply(vec![meta("a", "idle"), meta("b", "idle")], book.epoch());
        book.status_event("b", "working", None, 1);
        // `b` changed before this read went out, `a` after it.
        let read = book.epoch();
        book.status_event("a", "working", None, 2);
        book.list_reply(vec![meta("a", "idle"), meta("b", "idle")], read);
        assert_eq!(
            (book.status("a"), book.status("b")),
            (Some("working"), Some("idle"))
        );
    }

    #[test]
    fn only_a_deleted_session_drops_its_late_replies() {
        let mut book = SessionBook::default();
        book.created("left");
        book.created("gone");
        // The person switched away from `left` and deleted `gone`.
        book.remove("gone");
        assert_eq!(
            (book.is_deleted("left"), book.is_deleted("gone")),
            (false, true)
        );
    }

    #[test]
    fn a_deleted_session_never_comes_back() {
        let mut book = SessionBook::default();
        book.created("gone");
        let read = book.epoch();
        book.status_event("gone", "working", None, 1);
        book.remove("gone");
        book.list_reply(vec![meta("gone", "idle")], read);
        assert!(ids(&book).is_empty());
    }
}
