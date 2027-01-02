//! `claude-code::harness::release`: between turns, Claude Code lets go of a
//! conversation. Its background session ends and the worker forgets which
//! one it was, so the next turn starts a new one. The harness asks for it
//! when the conversation goes to another agent (`moves`). What the person always
//! allowed in it, and how it was launched, go too: they were for this agent.
//!
//! Nothing on disk is deleted: Claude Code keeps its transcript, and a
//! session the daemon's `claude rm` could cost a worktree stays in its list
//! (`bg::rm_safely`). What belongs to the conversation and not to the session
//! stays too ([`Sess::start_over`]).

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::cli::background::Tracker;
use crate::cli::sess::Sess;
use crate::cli::surface::{BusyReason, ReleaseResponse};
use crate::cli::whose::Whose;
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

/// What runs in the background, by name: the first three.
fn names(background: &Tracker) -> Option<String> {
    let running = background.live_labels();
    let mut names: Vec<String> = running.into_iter().map(|(_, name)| name).collect();
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    if more > 0 {
        names.push(format!("{more} more"));
    }
    (!names.is_empty()).then(|| names.join(", "))
}

/// How long a read of the transcript under way may take to end.
const READ: Duration = Duration::from_secs(1);

/// From here nothing of the conversation's session is written into it, until it
/// let go. Dropped before that, all goes on as it was.
struct Closing<'a> {
    worker: &'a Worker,
    id: &'a str,
    doubts: u64,
    done: bool,
}

impl Drop for Closing<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        // The engine may have gone away meanwhile, and the chat with it.
        let same = self.worker.doubts.load(Ordering::SeqCst) == self.doubts;
        self.worker.with(self.id, |s| {
            s.busy = false;
            s.whose = if same { Whose::Ours } else { Whose::Unknown };
        });
    }
}

impl Worker {
    /// Closes the conversation `id` to its session, unless something needs it.
    /// Checked and closed in one, so no read of the transcript begins between.
    async fn close<'a>(&'a self, id: &'a str) -> Result<Closing<'a>, BusyReason> {
        if let Some(reason) = self.held_by(id).await {
            return Err(reason);
        }
        let doubts = self.doubts.load(Ordering::SeqCst);
        let held = self.with(id, |s| {
            let held = holds(s);
            if held.is_none() {
                s.busy = true;
                s.whose = Whose::Another;
            }
            held
        });
        match held.flatten() {
            Some(reason) => Err(reason),
            None => Ok(Closing {
                worker: self,
                id,
                doubts,
                done: false,
            }),
        }
    }

    /// `<ns>::harness::release`. An error says why Claude Code did not let
    /// go; the conversation then still has its session.
    pub async fn on_release(
        self: &Arc<Self>,
        id: &str,
        moves: bool,
    ) -> Result<ReleaseResponse, String> {
        let answer = tokio::time::timeout(LIMIT, self.release(id, moves))
            .await
            .unwrap_or_else(|_| Err("Claude Code did not stop in time".into()))?;
        // It let go, whatever the disk says.
        if matches!(answer, ReleaseResponse::Released { .. })
            && !matches!(
                tokio::time::timeout(SAVE, self.save_now()).await,
                Ok(Ok(()))
            )
        {
            tracing::warn!(session = %id, "that Claude Code let go is not on disk yet: a restart before it is would go on with the old session");
        }
        Ok(answer)
    }

    async fn release(self: &Arc<Self>, id: &str, moves: bool) -> Result<ReleaseResponse, String> {
        let busy = |reason| {
            let what = self
                .with(id, |s| names(&s.background))
                .flatten()
                .filter(|_| reason == BusyReason::Background);
            Ok(ReleaseResponse::Busy { reason, what })
        };
        let Some((child, launching)) = self.with(id, |s| (s.parent.is_some(), s.launching.clone()))
        else {
            if moves {
                self.end_rules(id)?;
            }
            return Ok(ReleaseResponse::Released { asks: None });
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
        if let Some(reason) = self.held_by(id).await {
            return busy(reason);
        }
        let asks = match moves {
            true => self.asks_more(id).await,
            false => None,
        };
        let config = self.claude_config(id);
        // A terminal session the Chat only follows stays with the person.
        let bg = self
            .with(id, |s| s.bg.clone().filter(|_| !s.outside))
            .flatten();
        let look = match &bg {
            Some(bg) => self.restart_look_within(&config, bg, Some(LOOK)).await,
            None => Default::default(),
        };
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
        let mut closing = match self.close(id).await {
            Ok(closing) => closing,
            Err(reason) => return busy(reason),
        };
        if let Some(bg) = bg {
            if look.listed {
                crate::cli::bg::stop(&config, &bg)
                    .await
                    .map_err(|error| format!("{error:#}"))?;
                self.ended_in(&config, &bg).await?;
            }
            self.set_pane(id, None);
            self.forget_bg(id, &config, &bg, look.cwd.as_deref()).await;
        }
        self.with(id, |s| match moves {
            true => crate::cli::whose::leave(s),
            false => s.start_over(),
        });
        closing.done = true;
        tracing::info!(session = %id, moves, "Claude Code let go of the conversation: its next turn starts a new session");
        if moves && let Err(error) = self.end_rules(id) {
            self.save_state();
            return Err(error);
        }
        Ok(ReleaseResponse::Released { asks })
    }

    /// What needs the session now. A read of the transcript is waited for.
    async fn held_by(&self, id: &str) -> Option<BusyReason> {
        let until = tokio::time::Instant::now() + READ;
        while self.with(id, |s| s.busy && s.turn.is_none()) == Some(true)
            && tokio::time::Instant::now() < until
        {
            crate::cli::util::sleep_ms(25).await;
        }
        self.with(id, |s| holds(s))
            .flatten()
            .or_else(|| (self.running_subagents(id) > 0).then_some(BusyReason::Subagent))
    }
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;
