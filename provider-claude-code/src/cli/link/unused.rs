//! A Claude Code nobody uses ends: each takes memory. The next message starts
//! one in the same session.

use super::open::Open;
use crate::cli::subagents::modified_ms;
use crate::cli::util::now_ms;
use crate::cli::worker::Worker;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// How long nothing has to happen in the conversation. Its next message then
/// waits a moment for the start.
pub(super) const UNUSED: Duration = Duration::from_secs(15 * 60);

/// A sub-agent that wrote nothing for this long ended unseen.
const MISSED: Duration = Duration::from_secs(2 * 60 * 60);

/// Claude Code allows one MCP call to take this long.
const CALL: Duration = Duration::from_secs(28 * 60 * 60);

fn in_call(file: &Path) -> bool {
    let last = super::again::last_of(file);
    let Some(line) = last.lines().rfind(|line| !line.trim().is_empty()) else {
        return false;
    };
    let Ok(entry) = serde_json::from_str::<serde_json::Value>(line) else {
        return false;
    };
    entry["type"] == "assistant"
        && entry["message"]["content"]
            .as_array()
            .is_some_and(|blocks| blocks.iter().any(|block| block["type"] == "tool_use"))
}

impl Worker {
    /// Ends each Claude Code over the stream that was not used for a while and
    /// has nothing left to do.
    pub(crate) async fn end_unused(self: &Arc<Self>) {
        for (id, open) in self.links.all() {
            if !self.unused(&id, &open) {
                continue;
            }
            let Some(launching) = self.with(&id, |s| s.launching.clone()) else {
                continue;
            };
            // A start owns the conversation until it is through.
            let Ok(_launching) = launching.try_lock_owned() else {
                continue;
            };
            if self.unused(&id, &open) {
                tracing::info!(session = %id, "nobody used the conversation's Claude Code for a while: it ends");
                self.end_link(&id).await;
            }
        }
    }

    /// Whether nothing would end with it: no turn, no card, no message on its
    /// way, no command or sub-agent, and nothing it wants to wake up for.
    fn unused(&self, id: &str, open: &Open) -> bool {
        let long = UNUSED.as_millis() as u64;
        let quiet = self.with(id, |s| {
            s.turn.is_none()
                && s.asks.is_empty()
                && s.steers.is_empty()
                && s.behind.is_empty()
                && !crate::cli::message::waits(s)
                && s.background.live_labels().is_empty()
                && now_ms().saturating_sub(s.last_activity) >= long
        });
        quiet == Some(true)
            && open.free()
            && open.silent_for() >= UNUSED
            && !open.wakes_up()
            && !self.has_subagents(id)
    }

    /// Whether a sub-agent has not finished. It may wait for one long call and
    /// write nothing meanwhile, but the end of one is missed now and then.
    fn has_subagents(&self, id: &str) -> bool {
        let children = self.with(id, |s| s.children.clone()).unwrap_or_default();
        let now = now_ms();
        children.iter().any(|(_, child)| {
            if self.with(child, |c| c.ready && !c.done) != Some(true) {
                return false;
            }
            let file = self.jsonl_path(child);
            let Some(at) = file.as_deref().and_then(modified_ms) else {
                return true;
            };
            let age = Duration::from_millis(now.saturating_sub(at));
            age < MISSED || (age < CALL && file.as_deref().is_some_and(in_call))
        })
    }
}
