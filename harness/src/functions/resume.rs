//! `harness::resume` — a stopped chat goes on where it stopped, in every harness.
//! `harness::resume::get` says beforehand whether it can and how, so that no client has
//! to work it out from the transcript: a Resume button shows on `how`, and hands back the
//! `turn_id` it read.
//!
//! Nothing is added to what the person sees, and their last message is never sent a
//! second time: the agent gets it only when it never had it. Otherwise it is told to go
//! on, or, in a harness that declares `retry`, its worker tells it.

use std::collections::BTreeMap;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::ext_turn::{self, ExtTurnRecord};
use super::harnesses::{III, Route, resolve_route};
use crate::accounts;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::held_queue;
use crate::needs_you::{self, ItemKind};
use crate::stack::boxed;
use crate::types::message::AgentMessage;
use crate::types::model::ThinkingLevel;
use crate::types::turn::{TurnFailure, TurnRecord, TurnStatus};

pub const GET_ID: &str = "harness::resume::get";
pub const GET_DESC: &str = "Internal: whether a chat that stopped can go on, and how: `continue` (its \
     agent goes on), `resend` (its agent gets the message it never had) or `release` (only held \
     messages wait); else `why_not`. Read it again when a turn starts or ends, a card comes or goes, \
     or the queue changes.";

pub const RESUME_ID: &str = "harness::resume";
pub const RESUME_DESC: &str = "Internal: the person's Resume. A chat whose last turn failed, was \
     stopped or reached its step limit goes on in a new turn, then its held messages are released. \
     No message is added to the chat. `turn_id` from harness::resume::get names the turn it is \
     about: with another one since, or a running one, nothing happens (`already`).";

/// What the agent reads. A turn that was cut can have done more than it says, and
/// after a crash the end of its history can be gone, a commit it made among it.
pub(crate) const GO_ON: &str = "Continue where you left off. Your last turn was cut short, so a \
     command or other action it started may have finished or may still be running. Check before \
     you repeat one. The end of your history may be missing too: a commit you don't remember that \
     fits your task, branch and time is probably your own, so go on from it. Leave commits and \
     uncommitted changes that aren't part of your task alone.";

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct GetRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum How {
    Continue,
    Resend,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WhyNot {
    /// Its last turn ended by itself or stands before a fresh session, or it had none.
    Nothing,
    Running,
    /// A question, an approval or another card waits: its answer goes on.
    NeedsYou,
    /// The agent's own sub-agent.
    ReadOnly,
    /// The worker of its harness is not there.
    NotConnected,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GetResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<How>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<WhyNot>,
    /// The chat's last turn, for `harness::resume`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// Messages held in the queue, which going on releases too. Not those the agent may have
    /// already: they are sent again one by one, or with `harness::resume_queued`.
    pub held: usize,
    /// When the usage limit ends that the last turn failed on. The person can go on before:
    /// another model or account may be picked, or the limit lifted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<i64>,
}

/// What the next turn runs on when the person has picked it since. Absent: as the last.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct Picked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Naming this or `provider_options` drops the last turn's whole effort, as in
    /// `harness::send`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_level: Option<ThinkingLevel>,
    /// As in `harness::send`: by provider, `{}` for its defaults. Another harness only
    /// learns from it that no level is meant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_options: Option<BTreeMap<String, Value>>,
}

impl Picked {
    /// Whether the last turn's effort is replaced, by none too.
    pub(crate) fn names_effort(&self) -> bool {
        self.thinking_level.is_some() || self.provider_options.is_some()
    }
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ResumeRequest {
    pub session_id: String,
    /// The turn it is about. Absent: the last one, whichever that is.
    #[serde(default)]
    pub turn_id: Option<String>,
    #[serde(flatten)]
    pub picked: Picked,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResumeResponse {
    /// The turn that goes on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// Held messages that were released.
    pub released: usize,
    /// It goes on already, by another click or a message: nothing was done.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub already: bool,
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// It runs, or another one follows by itself.
    Running,
    /// It failed, was stopped or reached its step limit: there is more to do.
    Cut,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Last {
    turn_id: String,
    started_at: i64,
    end: End,
    /// Its agent never got the message.
    undelivered: bool,
    /// When the usage limit it failed on ends.
    limit_until_ms: Option<i64>,
}

fn limit_until(failure: Option<&TurnFailure>) -> Option<i64> {
    let details = failure?.details.as_ref()?;
    let until = details.resets_at_ms.filter(|_| details.usage_limit)?;
    i64::try_from(until).ok()
}

/// How long a reading waits for the note that a turn's end was announced.
const NOTED_WITHIN: Duration = Duration::from_secs(2);

fn only_owes_completion(turn: &TurnRecord) -> bool {
    turn.status.is_terminal() && !turn.continues && turn.owes_completion
}

impl From<&TurnRecord> for Last {
    fn from(turn: &TurnRecord) -> Self {
        let runs = !turn.status.is_terminal() || turn.continues || turn.owes_completion;
        let end = match turn.status {
            _ if runs => End::Running,
            TurnStatus::Failed | TurnStatus::Cancelled => End::Cut,
            _ if turn.stop_reason.as_deref() == Some("max_turns") => End::Cut,
            _ => End::Done,
        };
        Self {
            turn_id: turn.turn_id.clone(),
            started_at: turn.created_at,
            end,
            // iii's own agent reads the transcript, where the message is.
            undelivered: false,
            limit_until_ms: limit_until(turn.failure.as_ref()),
        }
    }
}

impl From<&ExtTurnRecord> for Last {
    fn from(turn: &ExtTurnRecord) -> Self {
        Self {
            turn_id: turn.turn_id.clone(),
            started_at: turn.started_at,
            end: match turn.status {
                TurnStatus::Failed | TurnStatus::Cancelled => End::Cut,
                TurnStatus::Completed => End::Done,
                _ => End::Running,
            },
            undelivered: turn.has_undelivered(),
            limit_until_ms: limit_until(turn.failure.as_ref()),
        }
    }
}

#[derive(Debug, Clone, Default)]
struct Facts {
    last: Option<Last>,
    held: usize,
    read_only: bool,
    needs_you: bool,
    connected: bool,
}

/// `now_ms`: for a limit that is over by then.
fn answer(facts: &Facts, now_ms: i64) -> GetResponse {
    let last = facts.last.as_ref();
    let end = last.map(|last| last.end);
    let no = |why| (None, Some(why));
    let mut until_ms = None;
    let how = match last {
        Some(last) if last.end == End::Cut && last.undelivered => Some(How::Resend),
        Some(last) if last.end == End::Cut => Some(How::Continue),
        _ if facts.held > 0 => Some(How::Release),
        _ => None,
    };
    let (how, why_not) = match how {
        _ if facts.read_only => no(WhyNot::ReadOnly),
        _ if end == Some(End::Running) => no(WhyNot::Running),
        None => no(WhyNot::Nothing),
        Some(_) if !facts.connected => no(WhyNot::NotConnected),
        Some(_) if facts.needs_you => no(WhyNot::NeedsYou),
        Some(how) => {
            let limit = last.and_then(|last| last.limit_until_ms);
            until_ms = limit.filter(|until| how != How::Release && *until > now_ms);
            (Some(how), None)
        }
    };
    GetResponse {
        how,
        why_not,
        turn_id: last.map(|last| last.turn_id.clone()),
        held: facts.held,
        until_ms,
    }
}

/// The chat as it is now, and where it runs.
async fn look(deps: &Deps, session_id: &str) -> Result<(Facts, Route), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let stored = deps.session().await.stored(session_id).await?;
    let Some(stored) = stored else {
        return Err(HarnessError::InvalidRequest(format!(
            "there is no session {session_id}"
        )));
    };
    let harness = stored.harness.as_deref().unwrap_or_default();
    let foreign = !harness.is_empty() && harness != III;
    let (route, last) = if foreign {
        let record = ext_turn::get_record(deps, session_id).await?;
        let route = resolve_route(deps, None, Some(session_id)).await;
        (
            route.map(|(route, _)| route),
            record.as_ref().map(Last::from),
        )
    } else {
        let read = || crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout);
        let mut turn = read().await?;
        // Its end was announced, and only the note of that is not stored yet: whoever
        // heard of it and asks now gets the answer from after it.
        if turn.as_ref().is_some_and(only_owes_completion) {
            // Not for long: a later turn can have the lock by now, for all of its step.
            let _guard = tokio::time::timeout(NOTED_WITHIN, deps.locks.guard(session_id)).await;
            turn = read().await?;
        }
        (Ok(Route::Iii), turn.as_ref().map(Last::from))
    };
    let last = match last {
        // The person started a fresh session since: nothing of it goes on.
        Some(last)
            if last.end == End::Cut
                && crate::fresh::is_before_line(deps, session_id, last.started_at).await? =>
        {
            Some(Last {
                end: End::Done,
                ..last
            })
        }
        Some(last) if last.end == End::Cut => Some(until_its_limit(deps, session_id, last).await),
        last => last,
    };
    let queued = crate::state::list_queued(&deps.iii, session_id, timeout).await?;
    let mut cards = deps.needs_you.list(&needs_you::ListRequest {
        session_id: Some(session_id.to_string()),
        ..Default::default()
    });
    // Not a card this turn waits for: a message of another session, and an answer that
    // was given and never reached the agent.
    let waits = |kind| !matches!(kind, ItemKind::Message | ItemKind::RelayFailed);
    cards.items.retain(|card| waits(card.kind));
    let facts = Facts {
        last,
        held: queued
            .iter()
            .filter(|row| held_queue::holds_up(row))
            .count(),
        read_only: super::send::is_read_only(&stored.metadata),
        needs_you: !cards.items.is_empty(),
        connected: route.is_ok(),
    };
    Ok((facts, route.unwrap_or(Route::Iii)))
}

/// A chat that waits for its usage limit says when it tries next, also where the provider
/// named no time. Unreadable, the failure's own time counts.
async fn until_its_limit(deps: &Deps, session_id: &str, last: Last) -> Last {
    match crate::limit_wait::waiting(deps, session_id, &last.turn_id, TurnStatus::Failed).await {
        Ok(Some(crate::limit_wait::WaitsFor::Limit(wait))) => Last {
            limit_until_ms: Some(wait.until_ms),
            ..last
        },
        // A provider that is away, or a sign-in: the person may try it at once.
        Ok(_) => last,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not read whether the chat waits for its usage limit");
            last
        }
    }
}

pub async fn get(deps: &Deps, req: GetRequest) -> Result<GetResponse, HarnessError> {
    let (facts, _) = look(deps, &req.session_id).await?;
    Ok(answer(&facts, AgentMessage::now_ms()))
}

fn refused(why: WhyNot) -> HarnessError {
    let message = match why {
        WhyNot::Nothing | WhyNot::Running => {
            "There is nothing to go on with: the conversation's last turn ended by itself."
        }
        WhyNot::NeedsYou => "The conversation waits for your answer to a card first.",
        WhyNot::ReadOnly => "This conversation belongs to an agent and can't be resumed here.",
        WhyNot::NotConnected => "The worker that runs this conversation's agent isn't running.",
    };
    HarnessError::rejected("nothing_to_resume", message, json!({ "why_not": why }))
}

pub async fn resume(deps: &Deps, req: ResumeRequest) -> Result<ResumeResponse, HarnessError> {
    // Before anything is awaited, as a send's: a stop that comes later is about the
    // turn this starts.
    let asked_at = deps.cancels.tick(None);
    let (facts, route) = look(deps, &req.session_id).await?;
    let state = answer(&facts, AgentMessage::now_ms());
    boxed(|| go(deps, &req, state, route, None, asked_at)).await
}

/// How the last turn of a chat stands, for what waits behind it when the harness starts:
/// read from the harness's own records, as nothing else may be there yet. `None`: it had
/// none, or nobody can tell.
pub(crate) async fn last_end(deps: &Deps, session_id: &str) -> Option<End> {
    let read = async {
        if let Some(record) = ext_turn::get_record(deps, session_id).await? {
            return Ok(Some(Last::from(&record).end));
        }
        let timeout = deps.cfg().await.session_timeout_ms;
        let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?;
        Ok::<_, HarnessError>(turn.map(|turn| Last::from(&turn).end))
    };
    read.await.unwrap_or_else(|error| {
        tracing::warn!(session_id, %error, "could not read how a chat's last turn stands");
        None
    })
}

/// Whether it can go on without the person: into a limit that still holds only they go.
fn goes_on_alone(state: &GetResponse) -> bool {
    state.how.is_some() && state.until_ms.is_none()
}

/// What became of a chat that was to go on by itself ([`after_restart`]).
pub(crate) enum Tried {
    /// Its agent is not there yet, a turn runs, or a card waits for the person.
    NotYet,
    WentOn,
    /// It could not, for this reason if there is one.
    Refused(Option<HarnessError>),
}

/// Whether iii's own loop would reach its model. Another harness asks its own.
async fn model_is_there(deps: &Deps, session_id: &str, route: &Route) -> bool {
    if !matches!(route, Route::Iii) {
        return true;
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    let turn = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await;
    let provider = turn.ok().flatten().and_then(|turn| turn.options.provider);
    deps.router().await.is_there(provider.as_deref()).await
}

/// [`resume`] without the person, of what [`held_queue::after_restart`] held.
pub(crate) async fn after_restart(deps: &Deps, session_id: &str) -> Tried {
    let asked_at = deps.cancels.tick(None);
    let (facts, route) = match look(deps, session_id).await {
        Ok(seen) => seen,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not see whether a chat can go on after a restart");
            return Tried::NotYet;
        }
    };
    let state = answer(&facts, AgentMessage::now_ms());
    if !goes_on_alone(&state) || !model_is_there(deps, session_id, &route).await {
        return Tried::NotYet;
    }
    let req = ResumeRequest {
        session_id: session_id.to_string(),
        turn_id: None,
        picked: Picked::default(),
    };
    let by = Some(held_queue::Release::AfterRestart);
    match boxed(|| go(deps, &req, state, route, by, asked_at)).await {
        Ok(went) if went.already || went.released > 0 => Tried::WentOn,
        Ok(_) => Tried::Refused(None),
        Err(error) => Tried::Refused(Some(error)),
    }
}

/// The chat goes on as `state` says. `by`: what of its queue is released, when that is not
/// for the chat to say.
async fn go(
    deps: &Deps,
    req: &ResumeRequest,
    state: GetResponse,
    route: Route,
    by: Option<held_queue::Release<'_>>,
    asked_at: i64,
) -> Result<ResumeResponse, HarnessError> {
    let session_id = req.session_id.as_str();
    let is_another = |turn: &String| state.turn_id.as_ref() != Some(turn);
    if state.why_not == Some(WhyNot::Running) || req.turn_id.as_ref().is_some_and(is_another) {
        return Ok(ResumeResponse {
            already: true,
            ..Default::default()
        });
    }
    let how = match (state.how, state.why_not) {
        (Some(how), _) => how,
        (None, why) => return Err(refused(why.unwrap_or(WhyNot::Nothing))),
    };
    // What waits along for a usage limit is not sent into it: the answer that gets
    // through lets it go. Read before the turn starts, which can end the wait.
    let release = match by {
        Some(by) => by,
        None if crate::limit_wait::queue::still_waits(deps, session_id).await => {
            held_queue::Release::Message
        }
        None => held_queue::Release::GoOn,
    };
    // The turn goes on first, then what waited behind it, as it was written.
    let turn_id = if how == How::Release {
        None
    } else {
        let last = state.turn_id.unwrap_or_default();
        let started = match route {
            Route::Iii => accounts::go_on(deps, session_id, &last, &req.picked, asked_at).await?,
            Route::Foreign(target) => {
                ext_turn::go_on(deps, &target, session_id, &last, &req.picked, asked_at).await?
            }
        };
        if started.is_none() {
            return Ok(ResumeResponse {
                already: true,
                ..Default::default()
            });
        }
        started
    };
    let mut released = 0;
    // A turn refused at once has ended: the messages would start in its place, and the
    // one it was about would be gone.
    if state.held > 0 && (turn_id.is_none() || still_runs(deps, session_id).await) {
        released = match Box::pin(held_queue::resume_at(deps, session_id, release, asked_at)).await
        {
            Ok(released) => released,
            // The turn runs. What stays held shows as held, with its own Resume.
            Err(error) if turn_id.is_some() => {
                tracing::warn!(session_id, %error, "resumed, but the held messages stay held");
                0
            }
            Err(error) => return Err(error),
        };
    }
    Ok(ResumeResponse {
        turn_id,
        released,
        already: false,
    })
}

/// Whether the chat's last turn did not end right away. Unreadable counts as running:
/// a release looks again under the lock.
async fn still_runs(deps: &Deps, session_id: &str) -> bool {
    match ext_turn::get_record(deps, session_id).await {
        Ok(Some(turn)) => turn.status == TurnStatus::Running,
        // iii's own turn: its step has only been queued.
        Ok(None) | Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::turn::TurnFailureDetails;

    const NOW: i64 = 1_800_000_000_000;

    fn last(end: End) -> Option<Last> {
        Some(Last {
            turn_id: "t".into(),
            started_at: 1,
            end,
            undelivered: false,
            limit_until_ms: None,
        })
    }

    fn facts(change: impl FnOnce(&mut Facts)) -> Facts {
        let mut facts = Facts {
            connected: true,
            ..Default::default()
        };
        change(&mut facts);
        facts
    }

    fn how(facts: &Facts) -> Result<How, WhyNot> {
        let answer = answer(facts, NOW);
        assert_eq!(answer.how.is_none(), answer.why_not.is_some());
        answer.how.ok_or_else(|| answer.why_not.unwrap())
    }

    // Prevents: a Resume where nothing is left to do, and none after a stop or an error.
    #[test]
    fn a_cut_turn_goes_on_and_a_finished_one_does_not() {
        for (end, held, expected) in [
            (None, 0, Err(WhyNot::Nothing)),
            (last(End::Done), 0, Err(WhyNot::Nothing)),
            (last(End::Running), 2, Err(WhyNot::Running)),
            (last(End::Cut), 0, Ok(How::Continue)),
            (last(End::Cut), 2, Ok(How::Continue)),
            (last(End::Done), 2, Ok(How::Release)),
            (None, 1, Ok(How::Release)),
        ] {
            let facts = facts(|f| (f.last, f.held) = (end.clone(), held));
            assert_eq!(how(&facts), expected, "{end:?} with {held} held");
        }
    }

    // Prevents: a click that goes past a card the person has not answered, into a chat
    // nobody runs, or into an agent's own sub-agent.
    #[test]
    fn what_stands_in_the_way_is_named() {
        let cut = |change: fn(&mut Facts)| {
            how(&facts(|f| {
                f.last = last(End::Cut);
                change(f);
            }))
        };
        assert_eq!(cut(|f| f.needs_you = true), Err(WhyNot::NeedsYou));
        assert_eq!(cut(|f| f.connected = false), Err(WhyNot::NotConnected));
        assert_eq!(cut(|f| f.read_only = true), Err(WhyNot::ReadOnly));
        let done = facts(|f| (f.last, f.needs_you) = (last(End::Done), true));
        assert_eq!(how(&done), Err(WhyNot::Nothing));
    }

    // Prevents: a person who can't try before the limit ends, though they picked another
    // account, a chat that goes into the limit by itself, and a time shown that is over.
    #[test]
    fn a_limit_says_until_when() {
        let limited = |until| {
            let mut cut = last(End::Cut).unwrap();
            cut.limit_until_ms = until;
            answer(&facts(|f| (f.last, f.held) = (Some(cut), 1)), NOW)
        };
        let ahead = limited(Some(NOW + 1));
        assert_eq!(
            (ahead.how, ahead.why_not, ahead.until_ms),
            (Some(How::Continue), None, Some(NOW + 1))
        );
        assert!(!goes_on_alone(&ahead));
        for until in [Some(NOW), None] {
            let over = limited(until);
            assert_eq!((over.how, over.until_ms), (Some(How::Continue), None));
            assert!(goes_on_alone(&over));
        }
    }

    // Prevents: a turn that goes on by itself read as over, and a limit read from a
    // failure that is none.
    #[test]
    fn a_turn_is_read_as_it_ended() {
        let read = |change: fn(&mut TurnRecord)| {
            let mut turn = crate::types::turn::tests::record();
            turn.status = TurnStatus::Completed;
            change(&mut turn);
            Last::from(&turn)
        };
        assert_eq!(read(|_| {}).end, End::Done);
        assert_eq!(read(|t| t.continues = true).end, End::Running);
        assert_eq!(read(|t| t.status = TurnStatus::Cancelled).end, End::Cut);
        let at_its_limit = read(|t| t.stop_reason = Some("max_turns".into()));
        assert_eq!(at_its_limit.end, End::Cut);

        let failed = |usage_limit| TurnFailure {
            code: "x".into(),
            retryable: false,
            details: Some(TurnFailureDetails {
                usage_limit,
                resets_at_ms: Some(7),
                ..Default::default()
            }),
        };
        assert_eq!(limit_until(Some(&failed(true))), Some(7));
        assert_eq!(limit_until(Some(&failed(false))), None);
    }
}
