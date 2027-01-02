//! A conversation goes on in another folder: its chat moved into a git
//! worktree, say.
//!
//! Every turn names the chat's folder. Claude Code never leaves the one it
//! started in, so the next turn that finds it idle ends it and starts it again
//! in the new one, with the same session (`ensure_claude`). It looks a session up
//! by the folder it starts in, so the transcript goes there first. Claude Code
//! asks for a new folder's trust there as for any other.

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use crate::cli::folder::{Shared, carry_session};
use crate::cli::sess::Sess;
use crate::cli::worker::{Worker, slug_for};

/// Takes the folder a turn names, where the harness says that it is the
/// conversation's own (`follow_folder`): an older one hands on whatever folder a
/// message named, an agent's too. Not for an agent's sub-agent: it works where the
/// harness checked. Any other turn changes nothing.
pub(crate) fn from_turn(s: &mut Sess, payload: &Value) {
    let follows = payload["follow_folder"] == true && !s.delegated;
    let named = payload["cwd"].as_str().filter(|_| follows);
    let Some(to) = named.filter(|to| Path::new(to).is_absolute()) else {
        return;
    };
    // Kept while it is being taken to one, whichever that is: it may not get there.
    let there = s.going_to.is_none() && crate::cli::bg::same_dir(to, &s.cwd);
    let to = (!there).then(|| to.to_string());
    if to != s.goes_to {
        s.goes_to_told = false;
    }
    if to.is_some() && to != s.goes_to {
        tracing::info!(session = %s.session_id, from = %s.cwd, ?to, "the conversation goes on in another folder");
    }
    s.goes_to = to;
}

/// Takes the conversation off to `to`, if that is still the folder it goes to and the
/// turn `asking` for it, if any, still runs. Both are looked at in the same step that
/// says it is on its way: a turn that names another folder comes before that, and it
/// stays, or after, and [`from_turn`] keeps what it named.
pub(crate) fn sets_out(s: &mut Sess, to: &str, asking: Option<&str>) -> bool {
    let runs = |turn: &str| (s.turn.as_ref()).is_some_and(|t| t.id == turn && !t.stopping);
    let wanted = s.goes_to.as_deref() == Some(to) && asking.is_none_or(runs);
    if wanted {
        s.going_to = Some(to.to_string());
    }
    wanted
}

/// Why Claude Code can't go on in `to`, before anything of it ends.
pub(crate) fn no_way(to: &str) -> Option<String> {
    let real = match leads_to(to) {
        Ok(real) => real,
        Err(why) => return Some(why),
    };
    // The transcript goes into a folder with all of that path in its name.
    (slug_for(&real).len() > LONGEST_NAME).then(|| {
        format!("the path of this chat's folder {to} is too long for Claude Code's transcripts")
    })
}

/// The folder `to` with its links resolved: Claude Code looks a session up by that
/// path, whatever name it was started under.
fn leads_to(to: &str) -> Result<String, String> {
    let real = std::fs::canonicalize(to).ok().filter(|real| real.is_dir());
    real.and_then(|real| real.into_os_string().into_string().ok())
        .ok_or_else(|| format!("this chat's folder {to} is not there"))
}

/// Claude Code names a folder with a longer path in a way of its own.
const LONGEST_NAME: usize = 200;

impl Worker {
    /// Says once in the Chat that Claude Code is at work and goes to `to` later.
    pub(crate) async fn tell_goes_later(self: &Arc<Self>, id: &str, to: &str) {
        let first = |s: &mut Sess| {
            let told = std::mem::replace(&mut s.goes_to_told, true);
            (!told).then(|| s.cwd.clone())
        };
        if let Some(Some(from)) = self.with(id, first) {
            let said = format!(
                "Claude Code is still at work in {from}, so this message goes to it there. It goes on in {to} with the first message that finds it idle."
            );
            self.notice(id, &said).await;
        }
    }

    /// Makes `to` the folder of the conversation `id`, which has set out for it
    /// ([`sets_out`]) and whose Claude Code ended: carries its transcript there and
    /// has the daemon forget the session, which it would start in the old folder
    /// again. `ran_in`: as for [`Self::move_folder`]. On an error everything is as
    /// it was.
    pub(crate) async fn goes_to(
        self: &Arc<Self>,
        id: &str,
        to: &str,
        ran_in: Option<&str>,
    ) -> Result<(), String> {
        let went = self.carry_to(id, to, ran_in).await;
        self.with(id, |s| {
            s.going_to = None;
            // Named while it was on its way there, and there it is.
            let at = s.cwd.clone();
            s.goes_to
                .take_if(|named| crate::cli::bg::same_dir(named, &at));
        });
        went
    }

    async fn carry_to(
        self: &Arc<Self>,
        id: &str,
        to: &str,
        ran_in: Option<&str>,
    ) -> Result<(), String> {
        let to = leads_to(to)?;
        let Some((bg_id, claude, from)) = self.with(id, |s| {
            (s.bg.clone(), s.claude_session_id.clone(), s.cwd.clone())
        }) else {
            return Err("conversation gone".into());
        };
        let config = self.claude_config(id);
        if let Some(bg_id) = &bg_id {
            self.ended_in(&config, bg_id).await?;
        }
        if let (Some(uuid), Some(source)) = (claude, self.jsonl_path(id)) {
            let folder = config.config_dir.join("projects").join(slug_for(&to));
            let carried =
                tokio::task::spawn_blocking(move || carry_session(&source, &folder, &uuid)).await;
            let carried = carried.map_err(|error| error.to_string());
            let carried = carried.and_then(|carried| carried.map_err(|error| error.to_string()));
            let shared = carried
                .map_err(|why| format!("the conversation could not be taken to {to} ({why})"))?;
            if let Shared::Copied { set_aside } | Shared::Kept { set_aside } = &shared
                && !set_aside.is_empty()
            {
                tracing::warn!(session = %id, ?set_aside, "the new folder had another copy of the conversation, set aside");
            }
        }
        if let Some(bg_id) = &bg_id {
            // One that stays listed starts as a copy there (a new id).
            self.forget_bg(id, &config, bg_id, ran_in).await;
        }
        self.with(id, |s| {
            s.cwd = to.clone();
            // What the last start recorded is for the old folder: should the next
            // one not come about, the one after passes every flag too.
            if let Some(launch) = s.launch.as_mut() {
                launch.forget();
            }
        });
        self.save_state();
        tracing::info!(session = %id, %from, %to, "Claude Code goes on in the conversation's new folder");
        Ok(())
    }
}

#[cfg(test)]
#[path = "goes_to_tests.rs"]
mod tests;
