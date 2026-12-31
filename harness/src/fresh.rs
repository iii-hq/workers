//! A fresh session in a chat that goes on: everything stays on screen, and
//! the agent starts with nothing that was said before.
//!
//! One entry in the transcript draws the line. It is a `compaction` record
//! with an empty summary and no kept tail, marked `cleared`: every reader of
//! the path opens its window behind such a record already, a fork takes it
//! along, going back to a message before it leaves it behind, and a harness
//! from before this module honours it too.

use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::child_report::ChildTurn;
use crate::clients::session::LoadedEntry;
use crate::context_path::COMPACTION;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::harnesses::{ForeignTarget, RELEASE_SUFFIX};
use crate::functions::switch::{Released, busy_words, call_release, observers};
use crate::types::message::AgentMessage;

/// How long an agent's worker is asked again that says its turn still runs. For the
/// harness it is over, so the worker only has to finish up. No call starts after that.
const LET_GO: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });
const LET_GO_EVERY: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 100 });

/// The command, alone in a message.
pub const COMMAND: &str = "/clear";
const CLEARED: &str = "cleared";

/// Whether `text` is the command: nothing around it, in any case, because a
/// phone writes a capital by itself. With words behind it, it is a sentence.
pub fn is_command(text: &str) -> bool {
    text.trim().eq_ignore_ascii_case(COMMAND)
}

/// The data of the entry that draws the line.
pub fn line(now_ms: i64) -> Value {
    json!({
        "summary": "",
        "tail_start_entry_id": null,
        "trigger": "clear",
        "timestamp": now_ms,
        CLEARED: true,
    })
}

/// Whether a `compaction` record's data draws the line instead of summing up
/// what came before.
pub fn is_line(data: &Value) -> bool {
    data[CLEARED] == true
}

/// The data of `entry`, when it is a line.
fn line_of(entry: &LoadedEntry) -> Option<&Value> {
    let custom = entry.custom.as_ref()?;
    (custom.custom_type == COMPACTION && is_line(&custom.data)).then_some(&custom.data)
}

/// `path` from the last line on: what the agent may know.
pub fn since_line(path: &[LoadedEntry]) -> &[LoadedEntry] {
    let line = path.iter().rposition(|entry| line_of(entry).is_some());
    &path[line.map_or(0, |at| at + 1)..]
}

/// Whether a line was drawn on `path` after `at_ms`. Not only the latest
/// `compaction` record: the fresh session may have been compacted since.
fn drawn_after(path: &[LoadedEntry], at_ms: i64) -> bool {
    path.iter()
        .filter_map(line_of)
        .filter_map(|line| line["timestamp"].as_i64())
        .any(|drawn| drawn >= at_ms)
}

pub(crate) fn refused(session_id: &str, reason: &str, message: impl Into<String>) -> HarnessError {
    HarnessError::rejected(
        "clear_refused",
        message.into(),
        json!({ "reason": reason, "session_id": session_id }),
    )
}

/// The transcript entry of the line that the send with `entry_id` draws: that
/// entry itself for a bare `/clear`, one beside it when a message follows.
fn line_id(entry_id: &str, bare: bool) -> String {
    match bare {
        true => entry_id.to_string(),
        false => format!("{entry_id}_fresh"),
    }
}

/// Starts a fresh session in the chat: draws the line for the send with
/// `entry_id`, `bare` when it is only the command. Answers whether it did:
/// with nothing said since the last line, or ever, the session is fresh
/// already. A refusal (`clear_refused` with a `reason`) writes nothing.
/// Asked again for the same send, also after its message was written, it finds
/// its own line and changes nothing.
///
/// `target` is the agent worker that runs the chat, none for iii's own loop.
/// The caller holds the session's lock and its place in `deps.compactions`,
/// and calls after the end of the last turn is stored, never while it runs:
/// this changes the stored turn, so read it again afterwards.
pub(crate) async fn begin(
    deps: &Deps,
    session_id: &str,
    target: Option<&ForeignTarget>,
    entry_id: &str,
    bare: bool,
) -> Result<bool, HarnessError> {
    let line_id = line_id(entry_id, bare);
    // Read before the turn is let go. A message that follows has a turn with an end of its own.
    let mut waited = match bare && !crate::stands_alone::is_followed(deps, session_id).await {
        true => crate::child_report::waited_after(deps, session_id)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(session_id, %error, "could not read whether a cleared chat waited");
                None
            }),
        false => None,
    };
    if let Some(ChildTurn::Iii(turn)) = &mut waited {
        // Its size is the old session's.
        turn.context_snapshot = None;
    }
    let refuse = |reason: &str, message: String| refused(session_id, reason, message);
    let session = deps.session().await;
    let metadata = session.metadata_of(session_id).await?.ok_or_else(|| {
        HarnessError::InvalidRequest(format!(
            "nothing to clear: session `{session_id}` does not exist"
        ))
    })?;
    is_clearable(session_id, &metadata)?;
    let path = session.messages_without_images(session_id).await?;
    let drawn = path.iter().any(|entry| entry.entry_id == line_id);
    let silent = |entry: &LoadedEntry| entry.message.is_none();
    if since_line(&path).iter().all(silent) {
        // A wait is from before the line then: a crash can have come between the two.
        forget_wait(deps, session_id, waited).await;
        return Ok(false);
    }
    if drawn {
        return Ok(false);
    }
    if crate::ask_store::open_count(deps, session_id).await? > 0 {
        let message = "This chat waits for your answer. Answer or dismiss it first, then clear.";
        return Err(refuse("open_card", message.into()));
    }
    match target {
        Some(target) => let_go(deps, session_id, target).await?,
        None => forget_known(deps, session_id).await?,
    }
    // Before the line, so that a line never stands over a goal that goes on.
    let ended = match target {
        Some(_) => None,
        None => {
            let is_written = |id: &str| path.iter().any(|entry| entry.entry_id == id);
            crate::goal::end_with_session(deps, session_id, is_written).await?
        }
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Err(error) = crate::context_snapshot::delete(&deps.iii, session_id, timeout).await {
        tracing::debug!(session_id, %error, "the old session's context size is still shown");
    }
    let line = line(AgentMessage::now_ms());
    session
        .append_custom(session_id, COMPACTION, line, &line_id, None)
        .await?;
    // An answer that met a usage limit stands above the line: nothing carries it on.
    forget_wait(deps, session_id, waited).await;
    if let Some(goal) = ended {
        crate::goal::say(deps, &goal).await;
    }
    if let Err(error) = tell_what_goes_on(deps, session_id, &line_id).await {
        tracing::warn!(session_id, %error, "the fresh session was not told what still runs from before");
    }
    Ok(true)
}

/// `waited`: the turn it waited after, when none follows. Its failure is the end now.
async fn forget_wait(deps: &Deps, session_id: &str, waited: Option<ChildTurn>) {
    if let Err(error) = crate::limit_wait::forget(deps, session_id).await {
        tracing::warn!(session_id, %error, "could not drop a cleared chat's wait for its usage limit");
        return;
    }
    if let Some(waited) = &waited {
        crate::child_report::say_over(deps, waited).await;
    }
}

/// Refuses a chat that never starts a fresh session, before one waits in its queue.
pub(crate) async fn check_clearable(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    match deps.session().await.metadata_of(session_id).await? {
        Some(metadata) => is_clearable(session_id, &metadata),
        None => Ok(()),
    }
}

fn is_clearable(session_id: &str, metadata: &Map<String, Value>) -> Result<(), HarnessError> {
    let refuse = |message: &str| Err(refused(session_id, "not_clearable", message));
    if crate::functions::send::is_read_only(metadata) {
        return refuse("This chat is read-only, so it can't start a fresh session.");
    }
    let parent = metadata.get("parent_session_id");
    if parent.is_some_and(Value::is_string) {
        return refuse("This chat belongs to a sub-agent. Clear the chat that started it instead.");
    }
    Ok(())
}

/// Says in the chat why a fresh session that waited its turn was refused.
/// Nobody waits for the answer of that send any more. One notice per
/// `attempt`: a number that is new each time the person lets it try again.
pub async fn say_refused(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    attempt: i64,
    error: &HarnessError,
) -> Result<(), HarnessError> {
    let refusal: Value = serde_json::from_str(&error.to_string()).unwrap_or_default();
    let why = match refusal["message"].as_str() {
        Some(message) => message.to_string(),
        None => format!("The fresh session could not start: {error}"),
    };
    let notice = json!({ "reason": "clear_refused", "message": why });
    let id = format!("{entry_id}_refused_{attempt}");
    let session = deps.session().await;
    session
        .append_custom(session_id, "notice", notice, &id, None)
        .await
}

/// What was started above the line goes on and reports into the fresh
/// session: watches, reminders, and sub-agents through the report that is
/// observed for each. The agent there never heard of it, so it is told once,
/// and the person sees the same: a `notice`, which the handoff passes on to an
/// agent worker that asks for it, and a `model_notice` for iii's own loop.
async fn tell_what_goes_on(
    deps: &Deps,
    session_id: &str,
    line_id: &str,
) -> Result<(), HarnessError> {
    let Some(labels) = observers(deps, session_id).await? else {
        return Ok(());
    };
    let session = deps.session().await;
    let message = format!(
        "Still running from before this fresh session: {labels}. What they report here is about work discussed above."
    );
    let shown = json!({ "reason": "fresh_session", "message": message });
    session
        .append_custom(session_id, "notice", shown, &format!("{line_id}_on"), None)
        .await?;
    let told = json!({ "role": "user", "timestamp": AgentMessage::now_ms(),
        "content": [{ "type": "text", "text": message }] });
    let told = crate::window::notice_data("fresh-session", &told);
    let id = format!("{line_id}_told");
    session
        .append_custom(session_id, crate::window::MODEL_NOTICE, told, &id, None)
        .await
}

/// Refuses for an agent whose worker can't start one, so that nobody waits for it.
pub(crate) fn can_let_go(session_id: &str, target: &ForeignTarget) -> Result<(), HarnessError> {
    if target.clear {
        return Ok(());
    }
    let name = target.name.as_str();
    let message =
        format!("{name} can't start a fresh session in this chat. Start a new chat instead.");
    Err(refused(session_id, "not_clearable", message))
}

/// The agent's worker ends its session of the chat. A crash between this and
/// the line leaves a chat without a line, and its next turn gets the earlier
/// messages as text: nothing claims a fresh session that isn't one.
async fn let_go(deps: &Deps, session_id: &str, target: &ForeignTarget) -> Result<(), HarnessError> {
    can_let_go(session_id, target)?;
    let name = target.name.as_str();
    let refuse = |reason: &str, message: String| Err(refused(session_id, reason, message));
    let release = format!("{}{RELEASE_SUFFIX}", target.namespace);
    let until = tokio::time::Instant::now() + LET_GO;
    let answer = loop {
        match call_release(deps, &release, session_id).await {
            Ok(Released::Busy(reason))
                if reason == "turn" && tokio::time::Instant::now() < until =>
            {
                tokio::time::sleep(LET_GO_EVERY).await;
            }
            answer => break answer,
        }
    };
    match answer {
        Ok(Released::Released) => crate::functions::ext_turn::start_over(deps, session_id).await,
        Ok(Released::Busy(reason)) => refuse("agent_busy", busy_words(name, &reason, "clear")),
        Err(detail) => refuse(
            "release_failed",
            format!("{name} did not let go of this chat ({detail}). Send /clear again."),
        ),
    }
}

/// What the next turn of iii's own loop would take over as known to the
/// agent: its to-do list, the files, function contracts and skills it read
/// above the line, and why the old context could not be compacted.
async fn forget_known(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::todo::delete(&deps.iii, session_id, timeout).await?;
    crate::file_ledger::forget(deps, session_id, timeout).await?;
    crate::autocompact::clear_backoff(deps, session_id).await;
    let Some(mut last) = crate::state::get_turn(&deps.iii, session_id, timeout).await? else {
        return Ok(());
    };
    last.functions_acknowledged = None;
    last.function_contract_ledger = Default::default();
    last.skill_ack = None;
    last.skills_started = false;
    last.context_snapshot = None;
    crate::state::put_turn(&deps.iii, &last, timeout).await
}

/// Refuses to run a turn again that started at `started_at`, before the
/// person started a fresh session: its message stands above the line, and
/// the agent would work on something it was made to forget.
pub(crate) async fn refuse_turn_before_line(
    deps: &Deps,
    session_id: &str,
    started_at: i64,
) -> Result<(), HarnessError> {
    if is_before_line(deps, session_id, started_at).await? {
        return Err(crate::accounts::nothing_to_retry(session_id));
    }
    Ok(())
}

/// Whether the person started a fresh session after the turn that started at `started_at`.
pub(crate) async fn is_before_line(
    deps: &Deps,
    session_id: &str,
    started_at: i64,
) -> Result<bool, HarnessError> {
    let session = deps.session().await;
    let path = session.messages_without_images(session_id).await?;
    Ok(drawn_after(&path, started_at))
}

#[cfg(test)]
#[path = "fresh_tests.rs"]
mod tests;
