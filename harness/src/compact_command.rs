//! `/compact` typed in a chat of iii's own loop: at once while nothing runs, at its place
//! in the queue while the agent works ([`crate::stands_alone`]), or at once beside the
//! running turn when the person says "Send now".
//!
//! The command leaves the queue when its compaction begins. That one runs in the
//! background: the chat shows "compacting context", a Stop ends it, and what waits behind
//! it goes on when it is over ([`go_on_after`]).
//!
//! What the end of a turn calls here hands out a box made in its own frame, as in
//! [`crate::held_queue`].

use futures_util::future::BoxFuture;
use serde_json::json;

use crate::compaction::{COMMAND_ROW, Command, Request, Running, command_data};
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::compact::compactable_session;
use crate::ids;
use crate::stands_alone::Picks;
use crate::state::QueuedMessage;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;

/// A person's `/compact` that is about to run.
pub(crate) struct Asked {
    pub session_id: String,
    /// The whole command, as the transcript keeps it.
    pub words: String,
    pub command: Command,
    pub model: String,
    pub provider: Option<String>,
    pub force: bool,
    /// The entry the command takes in the transcript.
    pub entry_id: String,
    pub compaction_id: String,
}

/// A compaction whose command stands in the transcript.
pub(crate) struct Ready {
    request: Request,
    compaction_id: String,
    /// `None`: another one runs, and this one only says so.
    running: Option<Running>,
}

impl Asked {
    /// Writes the command down. The row is written only for a compaction that starts: one
    /// that runs already answers `busy` under the command's id instead, so the sender's
    /// optimistic row becomes that notice.
    pub(crate) async fn begin(self, deps: &Deps) -> Result<Ready, HarnessError> {
        let running = deps
            .compactions
            .begin_stoppable(&self.session_id, &self.compaction_id);
        if running.is_some() {
            let data = command_data(
                &self.words,
                self.command.instructions.as_deref(),
                &self.compaction_id,
                AgentMessage::now_ms(),
            );
            let origin = json!({ "compaction_id": self.compaction_id });
            let session = deps.session().await;
            session
                .append_custom(
                    &self.session_id,
                    COMMAND_ROW,
                    data,
                    &self.entry_id,
                    Some(&origin),
                )
                .await?;
        }
        let request = Request {
            instructions: self.command.instructions,
            mark_working: true,
            force: self.force,
            entry_id: running.is_none().then_some(self.entry_id),
            ..Request::command(self.session_id, self.model, self.provider)
        };
        Ok(Ready {
            request,
            compaction_id: self.compaction_id,
            running,
        })
    }
}

impl Ready {
    /// Runs it to its end. The account is resolved here, not before: tmux may take a while.
    pub(crate) async fn run(self, deps: &Deps) {
        match self.running {
            Some(running) => {
                let request = self.request.on_conversation_account(deps).await;
                crate::compaction::run_claimed(deps, request, self.compaction_id, running).await;
            }
            None => {
                crate::compaction::run_busy(deps, self.request, self.compaction_id).await;
            }
        }
    }
}

/// Begins the `/compact` that waited as `row`, whose claim the caller holds, and takes it
/// off the queue. Refused for good, it says so in the chat and is gone: nothing that waits
/// behind it needs it. The caller runs it.
pub(crate) fn begin_queued<'a>(
    deps: &'a Deps,
    row: &'a QueuedMessage,
) -> BoxFuture<'a, Result<Option<Ready>, HarnessError>> {
    Box::pin(async move {
        let ready = match prepared(deps, row).await {
            Ok(asked) => Some(asked.begin(deps).await?),
            Err(error @ (HarnessError::InvalidRequest(_) | HarnessError::Rejected(_))) => {
                say_refused(deps, row, &error).await?;
                None
            }
            Err(error) => return Err(error),
        };
        let timeout = deps.cfg().await.session_timeout_ms;
        let deleted = crate::state::delete_queued(&deps.iii, &row.session_id, &row.id, timeout);
        if let Err(error) = deleted.await {
            // Only its answer may be lost: gone from the queue, nothing else would run it.
            if let Ok(Some(_)) = crate::state::queued_now(&deps.iii, row, timeout).await {
                return Err(error);
            }
        }
        Ok(ready)
    })
}

async fn prepared(deps: &Deps, row: &QueuedMessage) -> Result<Asked, HarnessError> {
    let last = compactable_session(deps, &row.session_id).await?;
    let picks = row.picks.clone();
    let picks = picks.or_else(|| last.map(|last| Picks::of(&last.options)));
    let Some(Picks {
        model, provider, ..
    }) = picks
    else {
        return Err(HarnessError::InvalidRequest(
            "nothing to compact: this session has no turn yet".into(),
        ));
    };
    let words = match &row.message {
        AgentMessage::User(user) => ContentBlock::join_text(&user.content),
        _ => String::new(),
    };
    let command = crate::compaction::parse(&words).unwrap_or(Command { instructions: None });
    Ok(Asked {
        session_id: row.session_id.clone(),
        words: words.trim().to_string(),
        command,
        model,
        provider,
        force: row.alone.is_some_and(|alone| alone.force),
        entry_id: row.entry_id.clone(),
        compaction_id: ids::new_compaction_id(),
    })
}

async fn say_refused(
    deps: &Deps,
    row: &QueuedMessage,
    error: &HarnessError,
) -> Result<(), HarnessError> {
    let message = format!("This chat could not be compacted: {error}");
    say(deps, row, "compaction_failed", &message, &row.entry_id).await
}

/// Another compaction runs now that the turn of `row` came: holds it, and all behind it.
pub(crate) fn hold_back<'a>(
    deps: &'a Deps,
    row: &'a QueuedMessage,
) -> BoxFuture<'a, Result<(), HarnessError>> {
    Box::pin(async move {
        crate::held_queue::hold_from(deps, row).await?;
        let message =
            "This chat was being compacted already when /compact was to run, so it waits.";
        // A release stamps it anew, so each try has its own number.
        let attempt = row.written_at.unwrap_or(row.queued_at);
        let id = format!("{}_refused_{attempt}", row.entry_id);
        say(deps, row, "compaction_busy", message, &id).await
    })
}

async fn say(
    deps: &Deps,
    row: &QueuedMessage,
    reason: &str,
    message: &str,
    id: &str,
) -> Result<(), HarnessError> {
    let notice = json!({ "reason": reason, "message": message, "tone": "warn" });
    let session = deps.session().await;
    session
        .append_custom(&row.session_id, "notice", notice, id, None)
        .await
}

/// Runs `ready` in the background, and then what waited for it.
pub(crate) fn run_later(deps: &Deps, session_id: &str, ready: Ready) {
    let (deps, session_id) = (deps.clone(), session_id.to_string());
    tokio::spawn(async move {
        let run = {
            let deps = deps.clone();
            // A task of its own: the queue goes on also when it panics.
            tokio::spawn(async move { ready.run(&deps).await })
        };
        if let Err(error) = run.await {
            tracing::warn!(%session_id, %error, "a compaction broke off");
        }
        go_on_after(&deps, &session_id).await;
    });
}

/// A compaction is over: goes on with what of the queue waited for it, unless a Stop took
/// that back.
async fn go_on_after(deps: &Deps, session_id: &str) {
    let _guard = deps.locks.guard(session_id).await;
    if let Err(error) = crate::turn_loop::alone::go_on_after_compaction(deps, session_id).await {
        tracing::warn!(session_id, %error, "could not go on with the queue behind a compaction");
    }
}
