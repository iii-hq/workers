//! The conversation list and the live turn status of every session.
//!
//! Rows come only from confirmed sources: `session::list` replies (user
//! sessions) and the user root sessions this TUI created itself. A status
//! event records the session's live status whatever the session is (a
//! sub-agent, an automation, a conversation another client started) and
//! never makes a row by itself: for a session without one it only asks for
//! the list to be read again.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::engine::Engine;
use crate::model::{SessionList, SessionMeta, TreeNode};

/// Use the same durable parent links as harness::session-tree. A sub-agent can
/// be on a later page than its parent or have a different session kind.
pub(super) async fn read_all(engine: &Engine) -> anyhow::Result<Vec<SessionMeta>> {
    let mut request = serde_json::json!({"limit": 200, "order": "created_desc"});
    let mut rows = Vec::new();
    let mut ids = HashSet::new();
    let mut cursors = HashSet::new();
    loop {
        let page: SessionList =
            serde_json::from_value(engine.call("session::list", request.clone()).await?)?;
        rows.extend(
            page.sessions
                .into_iter()
                .filter(|s| ids.insert(s.session_id.clone())),
        );
        let Some(cursor) = page.next_cursor else {
            break;
        };
        anyhow::ensure!(
            cursors.insert(cursor.clone()),
            "Repeated session list cursor"
        );
        request["cursor"] = cursor.into();
    }
    rows.sort_by_key(|s| std::cmp::Reverse(s.updated_at));
    Ok(rows)
}

#[derive(Debug, Default, Clone)]
pub(crate) struct SubAgents {
    by_root: HashMap<String, Vec<TreeNode>>,
}

impl SubAgents {
    pub(super) fn from_rows(rows: &[SessionMeta]) -> Self {
        let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
        for row in rows.iter().filter(|s| s.side_parent().is_none()) {
            if let Some(parent) = row.parent_id() {
                children.entry(parent).or_default().push(&row.session_id);
            }
        }
        let mut by_root = HashMap::new();
        for root in rows.iter().filter(|s| crate::folder::is_user_root(s)) {
            let mut nodes = Vec::new();
            let mut stack = vec![(root.session_id.as_str(), 0)];
            while let Some((parent, depth)) = stack.pop() {
                if depth > 0 {
                    nodes.push(TreeNode {
                        session_id: parent.into(),
                        depth,
                    });
                }
                if let Some(kids) = children.remove(parent) {
                    stack.extend(kids.into_iter().rev().map(|id| (id, depth + 1)));
                }
            }
            if !nodes.is_empty() {
                by_root.insert(root.session_id.clone(), nodes);
            }
        }
        Self { by_root }
    }

    pub(crate) fn descendants(&self, root: &str) -> &[TreeNode] {
        self.by_root.get(root).map_or(&[], Vec::as_slice)
    }
}

/// A session's effective turn status: the newest of its status events and
/// list observations, and when it was seen (a list row counts at the epoch
/// its read started).
#[derive(Debug, Clone)]
struct Effective {
    status: String,
    reason: Option<String>,
    epoch: u64,
}

/// What meta events wrote for a session, field by field, and when.
#[derive(Debug, Default, Clone)]
struct LiveMeta {
    /// Each field with the epoch of the event that last wrote it.
    title: Option<(String, u64)>,
    metadata: Option<(Value, u64)>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct SessionBook {
    /// Confirmed rows, newest first.
    rows: Vec<SessionMeta>,
    /// Effective status by session id, listed or not.
    effective: HashMap<String, Effective>,
    unread: HashSet<String>,
    attention_since: HashMap<String, std::time::Instant>,
    /// Meta events by session id.
    meta: HashMap<String, LiveMeta>,
    /// Bumped by every status and meta event; a list read captures it when
    /// issued.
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

    pub(super) fn created_here(&self, id: &str) -> bool {
        self.own.contains(id)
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
        // A deleted conversation records nothing any more.
        if self.deleted.contains(session_id) {
            return false;
        }
        self.epoch += 1;
        self.observe_status(session_id, status, reason.as_deref());
        self.effective.insert(
            session_id.to_string(),
            Effective {
                status: status.to_string(),
                reason: reason.clone(),
                epoch: self.epoch,
            },
        );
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

    /// The session was deleted: its row and everything known about it go,
    /// and the tombstone keeps later events and reads from recording it.
    pub(crate) fn remove(&mut self, session_id: &str) {
        self.rows.retain(|s| s.session_id != session_id);
        self.unread.remove(session_id);
        self.attention_since.remove(session_id);
        self.effective.remove(session_id);
        self.meta.remove(session_id);
        self.deleted.insert(session_id.to_string());
    }

    /// A meta event (title, metadata). True when the session has no row, so
    /// the list should be read again; it never makes a row by itself.
    pub(crate) fn meta_event(
        &mut self,
        session_id: &str,
        title: Option<String>,
        metadata: Option<Value>,
    ) -> bool {
        // A deleted conversation records nothing any more.
        if self.deleted.contains(session_id) {
            return false;
        }
        self.epoch += 1;
        let epoch = self.epoch;
        let live = self.meta.entry(session_id.to_string()).or_default();
        if let Some(title) = &title {
            live.title = Some((title.clone(), epoch));
        }
        if let Some(metadata) = &metadata {
            live.metadata = Some((metadata.clone(), epoch));
        }
        let Some(row) = self.rows.iter_mut().find(|s| s.session_id == session_id) else {
            return true;
        };
        if let Some(title) = title {
            row.title = title;
        }
        if let Some(metadata) = metadata {
            row.metadata = metadata;
        }
        false
    }

    /// A `session::list` reply issued at `epoch`. Each row it lists counts
    /// as an observation at that epoch: a status event newer than the read
    /// wins over it, else it becomes the session's effective status; a meta
    /// event newer than the read keeps its title and metadata. A confirmed
    /// row it omits but whose status changed after the read started after
    /// it, so it stays (unless deleted). Other omitted rows go, as the reply
    /// says; sessions seen only through events never become rows here.
    pub(crate) fn list_reply(&mut self, fresh: Vec<SessionMeta>, epoch: u64) {
        let mut fresh: Vec<SessionMeta> = fresh
            .into_iter()
            .filter(|s| !self.deleted.contains(&s.session_id))
            .collect();
        for meta in &mut fresh {
            match self.effective.get(&meta.session_id) {
                Some(newer) if newer.epoch > epoch => {
                    meta.status.clone_from(&newer.status);
                    meta.status_reason.clone_from(&newer.reason);
                }
                _ => {
                    self.observe_status(
                        &meta.session_id,
                        &meta.status,
                        meta.status_reason.as_deref(),
                    );
                    self.effective.insert(
                        meta.session_id.clone(),
                        Effective {
                            status: meta.status.clone(),
                            reason: meta.status_reason.clone(),
                            epoch,
                        },
                    );
                }
            }
            if let Some(live) = self.meta.get(&meta.session_id) {
                // Each field on its own: an event newer than the read for
                // one of them says nothing about the other.
                if let Some((title, _)) = live.title.as_ref().filter(|(_, at)| *at > epoch) {
                    meta.title.clone_from(title);
                }
                if let Some((metadata, _)) = live.metadata.as_ref().filter(|(_, at)| *at > epoch) {
                    meta.metadata.clone_from(metadata);
                }
            }
        }
        let newer_than_read = |id: &str| self.effective.get(id).is_some_and(|e| e.epoch > epoch);
        let listed: HashSet<_> = fresh.iter().map(|row| row.session_id.as_str()).collect();
        // Newest first, as a status event already placed them.
        let mut rows: Vec<SessionMeta> = self
            .rows
            .iter()
            .filter(|h| newer_than_read(&h.session_id) && !listed.contains(h.session_id.as_str()))
            .cloned()
            .collect();
        rows.extend(fresh);
        self.rows = rows;
    }

    /// The session's effective turn status, listed or not: the newest of its
    /// status events and list observations. A row going away never brings
    /// back an older one.
    pub(crate) fn awaiting(&self, id: &str) -> bool {
        self.status(id) == Some("done") && self.reason(id) == Some("awaiting answer")
    }

    fn observe_status(&mut self, id: &str, status: &str, reason: Option<&str>) {
        let waiting = status == "done" && reason == Some("awaiting answer");
        if waiting && !self.awaiting(id) {
            self.attention_since
                .insert(id.into(), std::time::Instant::now());
        } else if !waiting {
            self.attention_since.remove(id);
        }
        if matches!(status, "done" | "error") && self.status(id) == Some("working") {
            self.unread.insert(id.into());
        } else if status == "working" {
            self.unread.remove(id);
        }
    }

    pub(crate) fn visit(&mut self, id: &str) {
        self.unread.remove(id);
        self.attention_since.remove(id);
    }

    pub(crate) fn question_age(&self, id: &str) -> Option<std::time::Duration> {
        self.attention_since
            .get(id)
            .map(std::time::Instant::elapsed)
    }

    pub(crate) fn sub_agent_label(&self, id: &str) -> &str {
        if self.awaiting(id) {
            return "awaiting answer";
        }
        match self.status(id) {
            Some("done") if self.unread.contains(id) => "finished · unread",
            Some("error") if self.unread.contains(id) => "error · unread",
            status => status.unwrap_or(""),
        }
    }

    pub(crate) fn status(&self, session_id: &str) -> Option<&str> {
        self.effective.get(session_id).map(|e| e.status.as_str())
    }

    pub(crate) fn reason(&self, session_id: &str) -> Option<&str> {
        self.effective
            .get(session_id)
            .and_then(|e| e.reason.as_deref())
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
    fn sub_agent_attention_tracks_status_without_replaying_an_acknowledged_pulse() {
        let mut book = SessionBook::default();
        book.status_event("w", "working", None, 1);
        book.status_event("w", "done", None, 2);
        assert_eq!(book.sub_agent_label("w"), "finished · unread");
        book.visit("w");
        assert_eq!(book.sub_agent_label("w"), "done");
        book.status_event("w", "done", Some("awaiting answer".into()), 3);
        assert!(book.question_age("w").is_some());
        book.visit("w");
        book.status_event("w", "done", Some("awaiting answer".into()), 4);
        assert!(book.question_age("w").is_none());
        assert!(book.awaiting("w"));
        book.status_event("w", "working", None, 5);
        assert!(!book.awaiting("w"));
    }

    #[test]
    fn sub_agents_follow_parent_links_in_tree_order_and_exclude_side_chats() {
        let row = |id: &str, metadata| SessionMeta {
            metadata,
            ..meta(id, "done")
        };
        let mut rows = vec![
            row("leaf", serde_json::json!({"parent_session_id":"first"})),
            row("first", serde_json::json!({"parent_session_id":"root"})),
            row(
                "side",
                serde_json::json!({"side_chat_of":"root","parent_session_id":"root"}),
            ),
            row(
                "side-sub-agent",
                serde_json::json!({"parent_session_id":"side"}),
            ),
            row("second", serde_json::json!({"parent_session_id":"root"})),
            row("root", serde_json::json!({})),
            row("empty", serde_json::json!({})),
        ];
        rows[0].kind = Some("automation".into());
        let sub_agents = super::SubAgents::from_rows(&rows);
        let entries: Vec<_> = sub_agents
            .descendants("root")
            .iter()
            .map(|node| (node.session_id.as_str(), node.depth))
            .collect();
        assert_eq!(entries, [("first", 1), ("leaf", 2), ("second", 1)]);
        assert!(sub_agents.descendants("empty").is_empty());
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
    fn a_title_changed_during_a_read_survives_its_reply() {
        let mut book = SessionBook::default();
        let titled = |title: &str| SessionMeta {
            title: title.to_string(),
            ..meta("a", "idle")
        };
        book.list_reply(vec![titled("old")], book.epoch());
        let read = book.epoch();
        book.meta_event("a", Some("new".to_string()), None);
        book.list_reply(vec![titled("old")], read);
        let during = book.row("a").map(|s| s.title.clone());
        // A read issued after the event says what the engine has now.
        book.list_reply(vec![titled("newer")], book.epoch());
        let after = book.row("a").map(|s| s.title.clone());
        assert_eq!(
            (during.as_deref(), after.as_deref()),
            (Some("new"), Some("newer"))
        );
    }

    #[test]
    fn title_and_metadata_are_guarded_by_their_own_epochs() {
        let mut book = SessionBook::default();
        let row = |title: &str, project: &str| SessionMeta {
            title: title.to_string(),
            metadata: serde_json::json!({ "project": project }),
            ..meta("a", "idle")
        };
        book.list_reply(vec![row("old", "old")], book.epoch());
        // The title changes before a read goes out, the metadata after.
        book.meta_event("a", Some("renamed".to_string()), None);
        let read = book.epoch();
        book.meta_event("a", None, Some(serde_json::json!({ "project": "moved" })));
        // The read saw the rename but not the move.
        book.list_reply(vec![row("renamed by the engine", "old")], read);
        let a = book
            .row("a")
            .map(|s| (s.title.clone(), s.metadata["project"].clone()));
        assert_eq!(
            a,
            Some((
                "renamed by the engine".to_string(),
                serde_json::json!("moved")
            ))
        );
    }

    #[test]
    fn an_evicted_row_never_brings_back_an_older_status() {
        let mut book = SessionBook::default();
        book.list_reply(vec![meta("a", "idle")], book.epoch());
        book.status_event("a", "working", None, 1);
        // A read issued after that event sees the turn over.
        let read = book.epoch();
        book.list_reply(vec![meta("a", "idle")], read);
        // A later read no longer lists it: the row goes.
        book.list_reply(Vec::new(), book.epoch());
        assert_eq!((ids(&book).len(), book.status("a")), (0, Some("idle")));
    }

    #[test]
    fn an_older_read_answered_late_keeps_the_newer_observation() {
        let mut book = SessionBook::default();
        book.list_reply(vec![meta("a", "idle")], book.epoch());
        let old_read = book.epoch();
        book.status_event("a", "working", None, 1);
        let new_read = book.epoch();
        book.list_reply(vec![meta("a", "idle")], new_read);
        book.list_reply(vec![meta("a", "working")], old_read);
        assert_eq!(book.status("a"), Some("idle"));
    }

    #[test]
    fn a_deleted_session_keeps_no_status_or_meta() {
        let mut book = SessionBook::default();
        book.created("gone");
        book.status_event("gone", "working", None, 1);
        book.meta_event("gone", Some("title".to_string()), None);
        book.remove("gone");
        // Late events for it record nothing.
        let refresh = book.status_event("gone", "idle", None, 2);
        book.meta_event("gone", Some("late".to_string()), None);
        assert_eq!(
            (
                refresh,
                book.status("gone"),
                book.effective.len(),
                book.meta.len()
            ),
            (false, None, 0, 0)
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
