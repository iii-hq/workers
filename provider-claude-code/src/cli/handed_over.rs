//! A conversation that was handed over to Claude Code asks as the chat's
//! permission mode in the approval gate says (Manual, Auto, Full). The harness
//! marks each of its turns with `follow_chat_mode`, and the conversation goes by
//! it from its first such turn on ([`Follows`], saved).
//!
//! - Claude Code always runs it in its mode `default` and can't leave that for
//!   `bypassPermissions`, whatever `harness.claude_args`, a settings file or the
//!   Chat's skip setting say: they are about conversations nobody asked before.
//!   So does each way it starts again, and what is typed in its terminal.
//! - What it asks about is a card on Manual and on Auto. On Full it is allowed
//!   with no card ([`Worker::on_full`]). The mode is read at each question, so a
//!   change counts at once, in a turn that runs too.
//! - A project whose permission prompts are set to Ask is asked about on Full too.
//! - A plan stays the person's to approve.
//! - The mode never reaches Claude Code's flags, and no pick restarts it: that is
//!   for the conversations that began here (`chat_mode.rs`).
//!
//! Claude Code's own settings go on counting there as everywhere, the person's
//! and the project's: rules, agents and hooks. They can change the mode in the
//! terminal.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::worker::Worker;

const MODE_FN: &str = "approval::get-settings";
/// How long a question waits for the mode before it is a card.
const MODE_MS: u64 = 2_000;

/// Why a message does not go into a Claude Code that began before.
pub const BEGAN_BEFORE: &str = "it is still busy with work from before this conversation went by the chat's permission mode. Wait for that to finish, or stop it, then send the message again.";

/// The conversation goes by the chat's permission mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follows {
    /// The person set its project to ask, or nobody can say which project it
    /// is: it asks on Full too.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub always_ask: bool,
}

/// The chat's permission mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Manual,
    Auto,
    Full,
}

/// Whether the turn's skip setting is a word to ask, not just the default. None
/// when it says nothing of the project: the mode picked in the chat (`chat`)
/// is what this conversation goes by anyway, and no word to ask beyond it.
fn always_asks(payload: &Value) -> Option<bool> {
    let setting = payload.get("skip_permissions").filter(|s| s.is_object())?;
    if setting["source"] == "chat" {
        return None;
    }
    Some(setting["on"] != true && setting["source"] != "global")
}

/// The settings of such a conversation, which come before the person's.
pub fn restrict(settings: &mut Value) {
    crate::cli::delegated::restrict(settings);
    settings["permissions"]["defaultMode"] = json!("default");
}

/// Whether a Claude Code in `runs_in`, one of its own modes, asks about more
/// than `chat` says.
fn asks_more(runs_in: &str, chat: Mode) -> bool {
    match chat {
        _ if runs_in == "bypassPermissions" => false,
        Mode::Manual => false,
        Mode::Auto => runs_in != "auto",
        Mode::Full => true,
    }
}

impl Worker {
    /// The turn's `follow_chat_mode`, for this conversation from now on. An
    /// error when that can't be kept: the turn is not taken then.
    pub(crate) async fn take_chat_mode(
        self: &Arc<Self>,
        id: &str,
        payload: &Value,
    ) -> Result<(), String> {
        let (before, now) = self
            .with(id, |s| {
                let before = s.follows;
                if before.is_some() || payload["follow_chat_mode"] == true {
                    let kept = before.unwrap_or_default();
                    s.follows = Some(Follows {
                        always_ask: always_asks(payload).unwrap_or(kept.always_ask),
                    });
                }
                (before, s.follows)
            })
            .unwrap_or_default();
        if before == now {
            return Ok(());
        }
        let saved = self.save_now().await;
        if let Err(error) = &saved
            && before.is_none()
        {
            tracing::warn!(session = %id, %error, "that the conversation goes by the chat's permission mode could not be saved: the turn is not taken");
            self.with(id, |s| s.follows = None);
            return Err("Claude Code could not keep that this conversation asks as the chat's permission mode says. Send the message again.".into());
        }
        Ok(())
    }

    /// The chat's permission mode; None when nobody can say.
    async fn chat_mode(self: &Arc<Self>, id: &str) -> Option<Mode> {
        let call = self.call(MODE_FN, json!({ "session_id": id }), MODE_MS);
        let answer = tokio::time::timeout(Duration::from_millis(MODE_MS), call).await;
        let answer = answer.ok()?.ok()?;
        match answer["settings"]["mode"].as_str()? {
            "manual" => Some(Mode::Manual),
            "auto" => Some(Mode::Auto),
            "full" => Some(Mode::Full),
            _ => None,
        }
    }

    /// Whether `tool`, which Claude Code asks about in the conversation `id` or
    /// a sub-agent of it, runs with no card: the chat it was handed over with is
    /// on Full.
    pub(crate) async fn on_full(self: &Arc<Self>, id: &str, tool: &str) -> bool {
        let Some(owner) = self.rules_owner(id) else {
            return false;
        };
        let goes_by_it = self.with(&owner, |s| {
            let follows = s.follows.is_some_and(|follows| !follows.always_ask);
            follows && !s.limited && !s.delegated
        });
        // The mode of a chat that went on says nothing about this session.
        let goes_by_it = goes_by_it.filter(|_| self.is_ours(&owner));
        goes_by_it == Some(true)
            && tool != "ExitPlanMode"
            && self.chat_mode(&owner).await == Some(Mode::Full)
    }

    /// Whether the conversation asked about more than the chat's mode says, for
    /// the harness that hands it over; None when nobody can say. Asked before
    /// its session goes.
    pub(crate) async fn asks_more(self: &Arc<Self>, id: &str) -> Option<bool> {
        let (follows, started) = self.with(id, |s| (s.follows, s.launch.is_some()))?;
        if let Some(Follows { always_ask }) = follows {
            // It asked as the mode says, but for that.
            return match always_ask {
                true => self.chat_mode(id).await.map(|mode| mode != Mode::Manual),
                false => Some(false),
            };
        }
        if !started {
            return None;
        }
        let (me, owner) = (self.clone(), id.to_string());
        // It reads the transcript.
        let runs_in = tokio::task::spawn_blocking(move || me.runs_in(&owner));
        let runs_in = runs_in.await.ok()?.ok()?;
        if runs_in == "bypassPermissions" {
            return Some(false);
        }
        self.chat_mode(id)
            .await
            .map(|mode| asks_more(&runs_in, mode))
    }
}

#[cfg(test)]
#[path = "handed_over_tests.rs"]
mod tests;
