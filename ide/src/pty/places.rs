//! Making room when every place is taken.
//!
//! A terminal keeps its place after its program ends, so that its last output
//! can still be read. Only when a new one finds no place does the oldest ended
//! terminal that nobody shows give up its own.

use std::collections::HashMap;

use super::protocol::OpenResponse;
use super::session::SessionStatus;
use super::{
    PtyManager, PtySession, ensure_session_open, release_session_permit, remove_session,
    session_exited,
};

impl PtyManager {
    /// Clear the oldest ended terminal on no screen. Returns whether one went.
    /// Nothing is signalled, and one with a program still in its process group
    /// (a `nohup` child) is no ended terminal. `open_requests` is the caller's,
    /// which holds its lock.
    pub(super) async fn clear_oldest_ended(
        &self,
        open_requests: &mut HashMap<String, OpenResponse>,
    ) -> bool {
        let mut ended: Vec<_> = self
            .sessions
            .read()
            .await
            .iter()
            .filter(|(_, session)| session_exited(session).unwrap_or(false))
            .map(|(session_id, session)| {
                (session.opened_at_ms, session_id.clone(), session.clone())
            })
            .collect();
        ended.sort_by(|left, right| (left.0, &left.1).cmp(&(right.0, &right.1)));
        for (_, session_id, session) in ended {
            let mut lifecycle = session.lifecycle.lock().await;
            let shown = session.control.lock().await.status() == SessionStatus::Attached;
            if shown
                || ensure_session_open(&lifecycle).is_err()
                || has_live_program(&session)
                || release_session_permit(&session).is_err()
            {
                continue;
            }
            lifecycle.closed = true;
            drop(lifecycle);
            remove_session(&self.sessions, &session_id, &session).await;
            open_requests.retain(|_, response| response.session_id != session_id);
            return true;
        }
        false
    }
}

/// Unknown counts as live.
#[cfg(unix)]
fn has_live_program(session: &PtySession) -> bool {
    super::session_process_groups(session).map_or(true, |groups| {
        groups
            .into_iter()
            .any(|group| super::process_group_exists(group).unwrap_or(true))
    })
}

#[cfg(not(unix))]
fn has_live_program(_session: &PtySession) -> bool {
    false
}
