//! Notices: what the person is told of their conversations when they aren't
//! looking, decided once for all their devices.
//!
//! - [`decide`](mod@decide), [`open`], [`rest`] and [`route`] decide: what is
//!   worth a notice, and who gets it. No clock, no engine.
//! - [`loudness`] asks what the person switched off, at the moment of telling.
//! - [`hears`] is what the harness, `cron` and the consoles tell them.
//! - Here is what stands around it: the functions, the timer, and the state on
//!   disk ([`SCOPE`]), which is written before anything it says is done. So a
//!   restart neither rings again nor forgets.
//!
//! A notice says that something waits, and whether for an approval, for input or
//! for something only the person can do, never what: no title, no function's name and no word of a conversation is in
//! one, in the state, or in a log.

mod decide;
mod hears;
mod limit;
mod loudness;
mod open;
mod rest;
mod route;
mod wire;

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use self::decide::{Action, Event, Items, Presence, State, Waiting, decide};
use self::hears::Heard;
use self::loudness::Answers;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::types::message::AgentMessage;

pub use hears::{ON_RUN_ID, ON_SWITCHED_ID};
pub(crate) use hears::{
    chat_deleted, foreign_turn_ended, person_wrote, turn_ended, turn_started, waits_changed,
};
pub use wire::*;

/// The state scope of the open notices and of what was shown where.
pub const SCOPE: &str = "harness_notices";
const STATE_KEY: &str = "state";
/// How long one call of the state worker may take. A save is a read and a write,
/// and up to eight of both when somebody else writes too.
const SAVE_MS: u64 = 3_000;
/// When a write failed, the next try.
const SAVE_AGAIN_MS: i64 = 5_000;
/// How long approval-gate may be away before what it held counts as settled.
const GATE_GONE_MS: i64 = 5 * 60_000;
/// How much is kept of what is heard before the state was read.
const EARLY: usize = 1_000;
const TIMER: &str = "notices";

/// The notices of this harness. Cloned into [`Deps`]. Nothing is told before
/// [`start`] has read what was told.
#[derive(Clone)]
pub struct Notices {
    inner: Arc<tokio::sync::Mutex<Inner>>,
    timer: crate::timer::OneShots,
    /// Since when approval-gate has not answered; `None` while it does.
    gate_gone: Arc<Mutex<Option<i64>>>,
    settings_failed: loudness::Failed,
}

#[derive(Default)]
struct Inner {
    /// `None` until it was read.
    state: Option<State>,
    early: Vec<Heard>,
    /// The state on disk is older than `state`.
    unsaved: bool,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            timer: crate::timer::OneShots::new(),
            gate_gone: Arc::new(Mutex::new(Some(AgentMessage::now_ms()))),
            settings_failed: loudness::Failed::default(),
        }
    }
}

impl Notices {
    /// Whether the index says all of what approval-gate holds. While the gate
    /// is away (it restarts, or comes up after the harness) it says nothing.
    fn approvals_are_known(&self, now: i64) -> bool {
        self.gate_gone
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_none_or(|since| now - since > GATE_GONE_MS)
    }
}

/// Approval-gate was asked for what it holds: `answered`, and the Needs-you
/// index has it; or it is not there, and the index is about to forget it all.
pub(crate) fn gate_asked(deps: &Deps, answered: bool) {
    let was_gone = {
        let mut gone = deps
            .notices
            .gate_gone
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let was_gone = gone.is_some();
        *gone = (!answered).then(|| gone.unwrap_or_else(AgentMessage::now_ms));
        was_gone
    };
    if was_gone {
        // What was kept back while it was away can be settled now.
        hear(deps, Heard::Waits);
    }
}

/// Take in what was heard, in the background.
fn hear(deps: &Deps, heard: Heard) {
    let deps = deps.clone();
    tokio::spawn(async move { take_in(&deps, heard).await });
}

async fn take_in(deps: &Deps, heard: Heard) {
    {
        let mut inner = deps.notices.inner.lock().await;
        if inner.state.is_none() {
            // The comparison at the start covers what waits.
            let covered = !matches!(heard, Heard::Event(_) | Heard::Ended(_));
            if !covered && inner.early.len() < EARLY {
                inner.early.push(heard);
            }
            return;
        }
    }
    let heard = match heard {
        Heard::Ended(ending) => match hears::look_up(deps, ending).await {
            Some(event) => Heard::Event(event),
            None => return,
        },
        heard => heard,
    };
    step(deps, heard).await;
}

/// What waits in `chat`, its sub-agents and its side chats by the Needs-you
/// index; with what it held before of what the index can't name now.
fn waiting(deps: &Deps, state: &State, chat: &str, now: i64) -> Items {
    let mut items: Items = deps
        .needs_you
        .list(&Default::default())
        .items
        .into_iter()
        .filter(|item| item.main_session_id == chat)
        .map(|item| {
            let waiting = Waiting {
                kind: item.kind,
                raised_at: item.since_ms,
                need: item.reference.need,
            };
            (item.id, waiting)
        })
        .collect();
    let approvals = deps.notices.approvals_are_known(now);
    let actions = deps.needs_you.are_marks_read();
    keep_unread(&mut items, state.waits_in(chat), approvals, actions);
    items
}

/// Calls while approval-gate is away, and what only the person can do until the
/// marks are read after a start: that one is missing says nothing, so it still
/// waits.
fn keep_unread(items: &mut Items, held: Option<&Items>, approvals: bool, actions: bool) {
    for (id, held) in held.into_iter().flatten() {
        let is_known = match held.kind {
            _ if crate::needs_you::is_approval_id(id) => approvals,
            crate::needs_you::ItemKind::Action => actions,
            _ => true,
        };
        if !is_known && !items.contains_key(id) {
            items.insert(id.clone(), held.clone());
        }
    }
}

/// [`waiting`] in every conversation the index or `state` knows of.
fn all_waits(deps: &Deps, state: &State, now: i64) -> Vec<(String, Items)> {
    let index = deps.needs_you.list(&Default::default()).items;
    let chats: BTreeSet<String> = index
        .into_iter()
        .map(|item| item.main_session_id)
        .chain(state.waiting_chats().cloned())
        .collect();
    chats
        .into_iter()
        .map(|chat| {
            let items = waiting(deps, state, &chat, now);
            (chat, items)
        })
        .collect()
}

/// Everything `heard` is, as events, with the index read under the lock: the
/// last one sees the last change.
fn events(deps: &Deps, state: &State, heard: Heard, now: i64) -> Vec<Event> {
    match heard {
        Heard::Event(event) => vec![event],
        Heard::Waits => all_waits(deps, state, now)
            .into_iter()
            .map(|(chat, items)| Event::Waits { chat, items })
            .collect(),
        Heard::Restarted => vec![Event::Restarted {
            waits: all_waits(deps, state, now),
        }],
        // Looked up before it gets here.
        Heard::Ended(_) => Vec::new(),
    }
}

/// One step: decide, write it down, and only then do it. What is open after
/// it, and the revision; `None` before the state was read.
async fn step(deps: &Deps, heard: Heard) -> Option<(Vec<Notice>, u64)> {
    let mut inner = deps.notices.inner.lock().await;
    step_locked(deps, &mut inner, heard).await
}

async fn step_locked(deps: &Deps, inner: &mut Inner, heard: Heard) -> Option<(Vec<Notice>, u64)> {
    let before = inner.state.clone()?;
    let now = AgentMessage::now_ms();
    let mut was = kept(&before);
    let events = events(deps, &before, heard, now);
    let mut answers = Answers::default();
    let (state, actions) = loop {
        let mut state = before.clone();
        state.answers = answers;
        let mut actions = Vec::new();
        for event in &events {
            let (next, more) = decide(state, event.clone(), now);
            state = next;
            actions.extend(more);
        }
        answers = std::mem::take(&mut state.answers);
        if answers.missing().is_empty() {
            break (state, actions);
        }
        // Whether these are off decides what is told. Each round knows more, and
        // one without an answer is the last.
        loudness::ask(deps, &mut answers).await;
    };
    let is = kept(&state);
    // That time went by is nothing to write down.
    was["clock"] = is["clock"].clone();
    if inner.unsaved || is != was {
        inner.unsaved = !save(deps, is).await;
    }
    let answer = (state.notices(), state.revision);
    let again = inner.unsaved.then_some(now + SAVE_AGAIN_MS);
    match state.next_due().into_iter().chain(again).min() {
        Some(at) => arm(deps, at),
        None => {
            deps.notices.timer.cancel(TIMER);
        }
    }
    inner.state = Some(state);
    // Still under the lock, so consoles hear the changes in their order.
    for action in actions {
        act(deps, action).await;
    }
    Some(answer)
}

/// What of the state is on disk.
fn kept(state: &State) -> Value {
    serde_json::to_value(state).unwrap_or(Value::Null)
}

async fn save(deps: &Deps, state: Value) -> bool {
    match crate::state::state_set(&deps.iii, SCOPE, STATE_KEY, state, SAVE_MS).await {
        Ok(()) => true,
        Err(error) => {
            // Told all the same: twice after a restart is better than never.
            tracing::warn!(%error, "notices: could not write down what is shown; trying again");
            false
        }
    }
}

fn arm(deps: &Deps, at: i64) {
    let worker = deps.clone();
    deps.notices.timer.arm(TIMER, at, async move {
        step(&worker, Heard::Event(Event::Tick)).await;
    });
}

async fn act(deps: &Deps, action: Action) {
    let (op, notice, ring, all) = match action {
        Action::Show { notice, ring, all } => (ChangeOp::Show, notice, ring, all),
        Action::TakeBack { notice } => (ChangeOp::TakeBack, notice, None, false),
    };
    tracing::debug!(id = %notice.id, revision = notice.revision, kind = ?notice.kind, ?op, ?ring, all, "notice");
    let event = ChangedEvent {
        op,
        notice,
        ring,
        show_on: all.then_some(ShowOn::All),
    };
    let payload = serde_json::to_value(event).unwrap_or(Value::Null);
    crate::events::emit_void(&deps.iii, ON_CHANGED_FN, payload).await;
}

/// Read what was told, compare it with what waits now, and begin. Until the
/// state can be read nothing is told: on a guess, everything would ring again.
/// Called when the Needs-you index has its cards.
pub async fn start(deps: Deps) {
    let mut pause = Duration::from_millis(250);
    let stored = loop {
        match crate::state::state_get(&deps.iii, SCOPE, STATE_KEY, SAVE_MS).await {
            Ok(stored) => break stored,
            Err(error) => {
                tracing::warn!(%error, "notices: could not read what is shown; trying again");
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(60));
            }
        }
    };
    let read = (!stored.is_null()).then(|| serde_json::from_value::<State>(stored));
    let early = {
        let mut inner = deps.notices.inner.lock().await;
        let state = match read {
            Some(Ok(state)) => state,
            other => {
                if let Some(Err(_)) = other {
                    tracing::warn!("notices: what was shown is not readable; beginning anew");
                }
                unknown_past(&deps)
            }
        };
        inner.state = Some(state);
        // Under the same lock: whoever waits for it finds the comparison made.
        step_locked(&deps, &mut inner, Heard::Restarted).await;
        std::mem::take(&mut inner.early)
    };
    for heard in early {
        take_in(&deps, heard).await;
    }
    tracing::info!("notices: started");
}

fn unknown_past(deps: &Deps) -> State {
    let now = AgentMessage::now_ms();
    let waits = all_waits(deps, &State::default(), now);
    State::unknown_past(waits.iter().map(|(chat, items)| (chat, items)), now)
}

/// Observe what comes from outside, and [`start`] in the background.
pub fn register(deps: &Arc<Deps>) {
    hears::register(deps);
    let deps = (**deps).clone();
    tokio::spawn(start(deps));
}

fn device_of(device_id: &str) -> Result<String, HarnessError> {
    match device_id.trim() {
        "" => Err(HarnessError::InvalidRequest(
            "device_id must not be empty".into(),
        )),
        device_id => Ok(device_id.to_owned()),
    }
}

/// `harness::notices::present`.
pub async fn present(deps: &Deps, req: PresentRequest) -> Result<PresentResponse, HarnessError> {
    let ago = |ago: u64| i64::try_from(ago).unwrap_or(i64::MAX / 2);
    let presence = Presence {
        device: device_of(&req.device_id)?,
        used_ago: req.used_at_ms_ago.map(ago),
        chats: req.chats,
        shows: req.shows,
        gone: req.gone,
    };
    let after = step(deps, Heard::Event(Event::Present(presence))).await;
    Ok(PresentResponse {
        ok: after.is_some(),
        open: after.map(|(open, _)| open).unwrap_or_default(),
    })
}

/// `harness::notices::shown`.
pub async fn shown(deps: &Deps, req: ShownRequest) -> Result<ShownResponse, HarnessError> {
    let shown = Event::Shown {
        device: device_of(&req.device_id)?,
        id: req.id,
        revision: req.revision,
    };
    let ok = step(deps, Heard::Event(shown)).await.is_some();
    Ok(ShownResponse { ok })
}

/// `harness::notices::list`.
pub async fn list(deps: &Deps, _req: ListRequest) -> Result<ListResponse, HarnessError> {
    let inner = deps.notices.inner.lock().await;
    let state = inner.state.as_ref().ok_or_else(|| {
        HarnessError::State("the notices are not read yet: the harness is starting".into())
    })?;
    Ok(ListResponse {
        notices: state.notices(),
        revision: state.revision,
    })
}

#[cfg(test)]
mod tests;
