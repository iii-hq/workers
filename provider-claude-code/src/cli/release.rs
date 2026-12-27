//! `claude-code::harness::release`: between turns, Claude Code lets go of a
//! conversation. Its background session ends and the worker forgets which
//! one it was, so the next turn starts a new one. The harness asks for it
//! when the person starts a fresh session (`/clear`).
//!
//! Nothing on disk is deleted: Claude Code keeps its transcript, and a
//! session the daemon's `claude rm` could cost a worktree stays in its list
//! (`bg::rm_safely`). What belongs to the conversation and not to the session
//! stays too ([`Sess::start_over`]).

use std::sync::Arc;
use std::time::Duration;

use crate::cli::sess::Sess;
use crate::cli::surface::{BusyReason, ReleaseResponse};
use crate::cli::worker::Worker;

/// The harness gives up after 15 seconds.
const LIMIT: Duration = Duration::from_secs(11);
/// How long writing it down may hold the answer; it is tried again later.
const SAVE: Duration = Duration::from_secs(2);
/// How long the daemon may take to say whether Claude Code works.
const LOOK: Duration = Duration::from_secs(4);

/// What of the conversation still needs its session, as far as the worker
/// itself knows.
fn holds(s: &Sess) -> Option<BusyReason> {
    let on_the_way = !s.external.is_empty() || !s.steers.is_empty() || s.waking;
    if s.turn.is_some() || s.busy || on_the_way || s.switching > 0 || s.switch_to.is_some() {
        Some(BusyReason::Turn)
    } else if !s.asks.is_empty()
        || s.hooks_in_flight > 0
        || s.term_card.is_some()
        || s.dialog_since.is_some()
    {
        Some(BusyReason::Card)
    } else if s.held.is_some() || !s.behind.is_empty() {
        Some(BusyReason::Message)
    } else if s.copy_pending {
        // Its id comes later, and could be taken for the next session's.
        Some(BusyReason::Turn)
    } else if s.background.busy() {
        Some(BusyReason::Background)
    } else {
        None
    }
}

impl Worker {
    /// `<ns>::harness::release`. An error says why Claude Code did not let
    /// go; the conversation then still has its session.
    pub async fn on_release(self: &Arc<Self>, id: &str) -> Result<ReleaseResponse, String> {
        let answer = tokio::time::timeout(LIMIT, self.release(id))
            .await
            .unwrap_or_else(|_| Err("Claude Code did not stop in time".into()))?;
        // It let go, whatever the disk says.
        if answer == ReleaseResponse::Released
            && !matches!(
                tokio::time::timeout(SAVE, self.save_now()).await,
                Ok(Ok(()))
            )
        {
            tracing::warn!(session = %id, "that Claude Code let go is not on disk yet: a restart before it is would go on with the old session");
        }
        Ok(answer)
    }

    async fn release(self: &Arc<Self>, id: &str) -> Result<ReleaseResponse, String> {
        let busy = |reason| Ok(ReleaseResponse::Busy { reason });
        let Some((child, launching)) = self.with(id, |s| (s.parent.is_some(), s.launching.clone()))
        else {
            return Ok(ReleaseResponse::Released);
        };
        if child {
            return Err("the conversation belongs to a sub-agent".into());
        }
        // Held by a start of Claude Code. Never waited for: the turn's report
        // needs the harness's lock, which this call holds, and which keeps a
        // new turn away meanwhile.
        let Ok(_launching) = launching.try_lock_owned() else {
            return busy(BusyReason::Turn);
        };
        if let Some(reason) = self.held_by(id) {
            return busy(reason);
        }
        let config = self.claude_config(id);
        if let Some(bg) = self.with(id, |s| s.bg.clone()).flatten() {
            let look = self.restart_look_within(&config, &bg, Some(LOOK)).await;
            if look.busy {
                return busy(match look.only_waits {
                    true => BusyReason::Card,
                    false => BusyReason::Turn,
                });
            }
            if look.shell {
                return busy(BusyReason::Background);
            }
            // Something may have come while the daemon was asked.
            if let Some(reason) = self.held_by(id) {
                return busy(reason);
            }
            if look.listed {
                crate::cli::bg::stop(&config, &bg)
                    .await
                    .map_err(|error| format!("{error:#}"))?;
                self.ended_in(&config, &bg).await?;
            }
            self.set_pane(id, None);
            self.forget_bg(id, &config, &bg, look.cwd.as_deref()).await;
        }
        self.with(id, Sess::start_over);
        tracing::info!(session = %id, "Claude Code let go of the conversation: its next turn starts a new session");
        Ok(ReleaseResponse::Released)
    }

    fn held_by(&self, id: &str) -> Option<BusyReason> {
        self.with(id, |s| holds(s))
            .flatten()
            .or_else(|| (self.running_subagents(id) > 0).then_some(BusyReason::Subagent))
    }
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
