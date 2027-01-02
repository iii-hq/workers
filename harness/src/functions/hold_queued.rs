//! `harness::hold_queued`: a client says that the person has a waiting message open to edit,
//! and when they are done. Meanwhile it stays in the queue, held at its place
//! ([`HeldFor::Edit`]): no turn takes the words they are changing, and a client that goes
//! away in between leaves a paused message, not a lost one.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn;
use crate::functions::send_queued::claim;
use crate::held_queue::{self, HeldFor, Release};
use crate::side_chat::voice;
use crate::state::{QueuedMessage, enqueue_message, list_queued};

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct HoldQueuedRequest {
    pub session_id: String,
    /// The queued row (its client-visible `entry_id`).
    pub entry_id: String,
    /// `true` when the person opens it, `false` when they are done.
    pub held: bool,
    /// The place it is open in, by an id of the client's own. The message goes on once each
    /// place that opened it is done. Without it `held: false` lets it go for all of them.
    #[serde(default)]
    pub editor: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct HoldQueuedResponse {
    /// Whether it is held now. After `held: true`, `false` says that it can't be: it has
    /// left the queue, or was said aloud. After `held: false`, `true` says that it stays
    /// paused for another reason, such as a stop that came meanwhile.
    pub held: bool,
}

const EDITOR_MAX: usize = 100;
/// In so many places at once a message can be open.
const EDITORS_MAX: usize = 20;

pub async fn handle(
    deps: &Deps,
    req: HoldQueuedRequest,
) -> Result<HoldQueuedResponse, HarnessError> {
    // Before anything is awaited, as a send's: a stop that comes later is about it.
    let asked_at = deps.cancels.tick(None);
    let (session_id, entry_id) = (req.session_id.as_str(), req.entry_id.as_str());
    let editor = req.editor.as_deref();
    if editor.is_some_and(|editor| editor.len() > EDITOR_MAX) {
        let message = format!("`editor` is an id of at most {EDITOR_MAX} bytes.");
        return Err(HarnessError::InvalidRequest(message));
    }
    super::delete_session_tree::ensure_live(deps, session_id).await?;
    // Nobody edits in a chat nobody may write in; what was held before can go on.
    if req.held
        && let Some(stored) = deps.session().await.stored(session_id).await?
    {
        super::send::ensure_writable(&stored.metadata, session_id)?;
    }
    let held = match req.held {
        true => hold(deps, session_id, entry_id, editor).await?,
        false if leave(deps, session_id, entry_id, editor).await? => true,
        false => let_go(deps, session_id, entry_id, asked_at).await?,
    };
    Ok(HoldQueuedResponse { held })
}

async fn hold(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    editor: Option<&str>,
) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some((mut row, guard)) = claim(deps, session_id, entry_id, false).await? else {
        return Ok(false);
    };
    if row.held && row.held_for == Some(HeldFor::Edit) {
        if let Some(editor) = editor.filter(|id| !row.editors.iter().any(|open| open == id)) {
            row.editors.push(editor.into());
            // The oldest are places that are gone without a word.
            let over = row.editors.len().saturating_sub(EDITORS_MAX);
            row.editors.drain(..over);
            enqueue_message(&deps.iii, &row, timeout).await?;
        }
        return Ok(true);
    }
    // Those go on by themselves, which would send it from under the person's hands.
    if row.held && !matches!(row.held_for, Some(HeldFor::Limit | HeldFor::GoesOn)) {
        return Ok(true);
    }
    // Words said aloud are never held: they are taken out and written anew.
    if voice::returnable(row.voice.as_ref()) {
        return Ok(false);
    }
    let held = QueuedMessage {
        held: true,
        held_for: Some(HeldFor::Edit),
        editors: editor.map(str::to_string).into_iter().collect(),
        ..row
    };
    enqueue_message(&deps.iii, &held, timeout).await?;
    drop(guard);
    held_queue::announce(deps, &[held]).await;
    Ok(true)
}

/// `editor` is done with the message, or whoever had it open. Whether another place still
/// has it open: then it stays held.
async fn leave(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    editor: Option<&str>,
) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let Some((mut row, _guard)) = claim(deps, session_id, entry_id, false).await? else {
        return Ok(false);
    };
    if !row.held || row.held_for != Some(HeldFor::Edit) {
        return Ok(false);
    }
    let open = row.editors.len();
    row.editors
        .retain(|id| editor.is_some_and(|gone| id != gone));
    if row.editors.len() != open {
        enqueue_message(&deps.iii, &row, timeout).await?;
    }
    Ok(!row.editors.is_empty())
}

async fn let_go(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    asked_at: i64,
) -> Result<bool, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let released =
        held_queue::release(deps, session_id, Release::Edited(entry_id), asked_at).await?;
    if !released.is_empty()
        && !held_queue::held_by_a_stop(deps, session_id, asked_at, &released).await?
        && let Err(error) = go_on(deps, session_id, entry_id, &released, asked_at).await
    {
        held_queue::hold_again(deps, released).await;
        return Err(error);
    }
    let rows = list_queued(&deps.iii, session_id, timeout).await?;
    Ok(rows.iter().any(|row| row.entry_id == entry_id && row.held))
}

/// The turn it waited behind can have ended meanwhile, and nothing else starts it then. One
/// that waits for the end of a turn still waits for an open question.
async fn go_on(
    deps: &Deps,
    session_id: &str,
    entry_id: &str,
    released: &[QueuedMessage],
    asked_at: i64,
) -> Result<(), HarnessError> {
    // The chat came to its usage limit, or waits there still: along with the others.
    if crate::limit_wait::queue::still_waits(deps, session_id).await {
        let held = held_queue::hold(deps, released.to_vec(), HeldFor::Limit).await?;
        held_queue::announce(deps, &held).await;
        // The wait can have ended in between, without this one.
        if crate::limit_wait::queue::keeps(deps, session_id, entry_id).await? {
            return Ok(());
        }
    }
    if ext_turn::get_record(deps, session_id).await?.is_some() {
        let _guard = deps.locks.guard(session_id).await;
        return ext_turn::start_idle(deps, session_id, Some(asked_at)).await;
    }
    // Without the session lock: a step holds it as long as its functions run, and a turn
    // that is not over yet reads the queue once more when it ends.
    if held_queue::runs(deps, session_id).await? {
        return Ok(());
    }
    let _guard = deps.locks.guard(session_id).await;
    crate::turn_loop::alone::start_waiting(deps, session_id, true).await
}
