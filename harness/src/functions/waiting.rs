//! `harness::waiting::list` — what a chat waits for, in one list, so that every
//! client says the same: its sub-agents, its commands, its observers and timers, and the
//! cards that need a person, its sub-agents' too. `harness::waiting::stop` ends one
//! entry, so no client has to know whose it is.
//!
//! `waiting` and `running` are two things: the agent goes on by itself after what is
//! `waiting`, while nobody waits for what is `running`, such as a dev server. Read
//! where it is stored or runs, never kept: it cannot name something that has ended.

use std::collections::BTreeSet;

use futures_util::future::join_all;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::harnesses::BACKGROUND_SUFFIXES;
use super::observers_list::{self, ObserversDisposeRequest, binding_label};
use super::stop::StopRequest;
use crate::bindings::{Binding, expiry::notified_session, is_active_observer};
use crate::clients::session::SessionLink;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::needs_you::{self, ItemKind};
use crate::types::message::AgentMessage;

mod commands;
mod heard;
mod person;

pub(crate) use commands::job_id;
use commands::{Running, ask};
pub(crate) use heard::job_ended;
pub use heard::{Ears, ON_WORK_CHANGED_DESC, ON_WORK_CHANGED_ID, on_work_changed};
pub(crate) use person::{
    Mark, SCOPE as PERSON_SCOPE, clear as clear_needs_person, clear_after_a_repeat,
    look_at_all as look_at_needs_person,
};
pub use person::{
    NEEDS_PERSON_DESC, NEEDS_PERSON_ID, NeedsPersonRequest, NeedsPersonResponse, needs_person,
    start as start_needs_person,
};

pub const LIST_ID: &str = "harness::waiting::list";
pub const LIST_DESC: &str = "Internal: what a chat waits for, as one list: sub-agents, commands, \
     observers, timers, and cards that need a person, its sub-agents' too. `waiting` is true while the agent \
     goes on by itself after one of them; `unknown` names what could not be read. \
     harness::on-waiting-changed says when to read it again, also when it rings during a read.";

pub const STOP_ID: &str = "harness::waiting::stop";
pub const STOP_DESC: &str = "Internal: a person stops one entry of harness::waiting::list, by its id. \
     The chat's own turn is harness::stop's.";

/// An observer still there this long after its deadline should have told its chat.
const OVERDUE_MS: i64 = 60_000;

/// A command gets some seconds to end by itself.
const STOP_TIMEOUT_MS: u64 = 15_000;

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct ListRequest {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Subagent,
    /// A command in the background.
    Command,
    /// A command that listens on a port.
    Server,
    /// A command whose output wakes the agent.
    Monitor,
    /// An event of another worker that the agent observes.
    Observer,
    Timer,
    Approval,
    Question,
    /// Another card only a person can settle.
    Person,
    /// The agent said what only the person can do (`harness::waiting::needs-person`).
    /// `title` is that.
    Action,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The agent goes on by itself when it is done.
    Waiting,
    /// It runs along, and nobody waits for it.
    Running,
    /// Only a person can end it.
    NeedsYou,
    /// It should have ended or said something by now.
    Stuck,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Entry {
    /// The same for as long as it lasts.
    pub id: String,
    pub kind: Kind,
    pub state: State,
    /// A sub-agent's name, what the agent calls a command or its program, what an
    /// observer waits for, a card's summary. Never a command line, which can hold a
    /// password. Absent when nobody gave it words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Since when (epoch ms). Absent when it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_ms: Option<i64>,
    /// When it ends at the latest: a timer's time, an observer's deadline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_ms: Option<i64>,
    /// The chat to open for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// A server's `id` in `shell::servers::list`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<String>,
    pub can_stop: bool,
    /// Something ends with it that iii did not start, or can, as long as nobody can say
    /// whether it is a server: the person is asked before harness::waiting::stop, which
    /// then gets `asked`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask_first: bool,
    /// The `action` in this list hangs on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_person: bool,
    /// Why the last stop of it failed, where its worker says so afterwards.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_error: Option<String>,
    #[serde(skip)]
    #[schemars(skip)]
    end: Option<End>,
    /// The observer it stands for, which is no entry of its own.
    #[serde(skip)]
    #[schemars(skip)]
    observer: Option<String>,
    /// The id its agent has of a job: `id` has the run in it.
    #[serde(skip)]
    #[schemars(skip)]
    job_id: Option<String>,
}

/// Who ends an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum End {
    Agent(String),
    Observer(String),
    Job {
        namespace: Option<String>,
        session_id: String,
        id: String,
    },
    Server(String),
    Background {
        harness: String,
        id: String,
    },
}

impl Entry {
    fn new(id: String, kind: Kind, state: State, end: Option<End>) -> Self {
        Self {
            id,
            kind,
            state,
            title: None,
            since_ms: None,
            until_ms: None,
            session_id: None,
            server_id: None,
            can_stop: end.is_some(),
            ask_first: false,
            needs_person: false,
            stop_error: None,
            end,
            observer: None,
            job_id: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Subagents,
    Commands,
    /// Which commands are servers, and the servers whose command has ended. A command
    /// nobody can tell from a server is `running`.
    Servers,
    Observers,
}

impl Part {
    /// Whether the entry `id` is missing from a list because this part of it is.
    fn holds(self, id: &str) -> bool {
        let of = |kind: &str| id.starts_with(kind);
        match self {
            Part::Subagents => of("agent:"),
            Part::Commands => of("command:"),
            Part::Servers => of("server:"),
            Part::Observers => of("observer:"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListResponse {
    /// The agent goes on by itself after an entry that is `waiting`.
    pub waiting: bool,
    /// The harness's clock, for how long something has lasted.
    pub now_ms: i64,
    /// When the turn that runs now began. What came after it is the turn's own work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_started_ms: Option<i64>,
    /// What needs a person first, then the oldest first.
    pub items: Vec<Entry>,
    /// What could not be read. An empty list with something here is not "nothing".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown: Vec<Part>,
}

pub async fn list(deps: &Deps, req: ListRequest) -> Result<ListResponse, HarnessError> {
    read_list(deps, &req.session_id, true).await
}

/// `shown`: a client shows it, so its servers are looked for from now on.
async fn read_list(
    deps: &Deps,
    session_id: &str,
    shown: bool,
) -> Result<ListResponse, HarnessError> {
    let now = AgentMessage::now_ms();
    let session = deps.session().await;
    let store = deps.bindings().await;
    let (bindings, children) = tokio::join!(store.list_counted(), session.children(session_id));
    let mut unknown = Vec::new();
    let mut read = |part, error: HarnessError| {
        tracing::warn!(session_id, ?part, %error, "could not read what a chat waits for");
        if !unknown.contains(&part) {
            unknown.push(part);
        }
    };
    let (bindings, malformed) = bindings.unwrap_or_else(|error| {
        read(Part::Observers, error);
        (Vec::new(), 0)
    });
    if malformed > 0 {
        let error = format!("{malformed} stored observers are malformed");
        read(Part::Observers, HarnessError::State(error));
    }
    let children = children.unwrap_or_else(|error| {
        read(Part::Subagents, error);
        Vec::new()
    });
    let mut items = subagents(session_id, &bindings, &children);
    let started = join_all(items.iter().map(|item| started_at(deps, item)));
    let (started, turn_started_ms) = tokio::join!(started, running_since(deps, session_id));
    for (item, started) in items.iter_mut().zip(started) {
        item.since_ms = started.or(item.since_ms);
    }
    let mut observers = observers(session_id, &bindings, now);
    let listed = |id: &str| {
        items
            .iter()
            .any(|item| item.session_id.as_deref() == Some(id))
    };
    let ended = children.iter().map(|child| &*child.session_id);
    let ended = ended.filter(|id| !listed(id)).collect();
    let mut running = Running::read(deps, session_id, ended, shown).await;
    for (part, error) in running.unread.drain(..) {
        read(part, error);
    }
    let commands = running.entries(session_id, &bindings, &items, &mut observers);
    items.extend(commands.into_iter().chain(observers));
    let cards = deps
        .needs_you
        .list(&needs_you::ListRequest::default())
        .items;
    for card in cards.iter().filter(|card| card.session_id == session_id) {
        for item in &mut items {
            let ids = &card.reference.entry_ids;
            item.needs_person |=
                ids.contains(&item.id) || item.observer.as_ref().is_some_and(|id| ids.contains(id));
        }
    }
    items.extend(cards.iter().filter_map(|card| for_person(session_id, card)));
    items.sort_by_key(|item| (item.state != State::NeedsYou, item.since_ms));
    Ok(ListResponse {
        waiting: items.iter().any(|item| item.state == State::Waiting),
        now_ms: now,
        turn_started_ms,
        items,
        unknown,
    })
}

/// The children that work, or wait themselves. Their own children are theirs to name:
/// a child with one that works waits for its report.
fn subagents(session_id: &str, bindings: &[Binding], children: &[SessionLink]) -> Vec<Entry> {
    let active: Vec<&Binding> = bindings
        .iter()
        .filter(|b| is_active_observer(b, 0))
        .collect();
    let parked: BTreeSet<&str> = active.iter().map(|b| notified_session(b)).collect();
    let on_children: BTreeSet<&str> = active
        .iter()
        .filter(|b| crate::child_report::mode(b).is_some())
        .map(|b| notified_session(b))
        .collect();
    let reported: BTreeSet<&str> = active
        .iter()
        .filter(|b| notified_session(b) == session_id)
        .filter_map(|b| b.source.as_ref()?.args.as_ref()?["session_id"].as_str())
        .collect();
    let works = |child: &SessionLink| child.status.as_deref() == Some("working");
    children
        .iter()
        .filter(|child| works(child) || parked.contains(&*child.session_id))
        .map(|child| {
            // An agent's own sub-agent reports to it without the harness.
            let state = if child.read_only || reported.contains(&*child.session_id) {
                State::Waiting
            } else {
                State::Running
            };
            // An agent's own sub-agent is its worker's to end. One that only waits for
            // an observer goes on waiting after a stop: that observer is listed in its
            // own chat, with its Stop.
            let end = (!child.read_only
                && (works(child) || on_children.contains(&*child.session_id)))
            .then(|| End::Agent(child.session_id.clone()));
            Entry {
                title: child.name.clone(),
                // Of a sub-agent without a turn here, its chat began with it.
                since_ms: child.created_at,
                session_id: Some(child.session_id.clone()),
                ..Entry::new(
                    format!("agent:{}", child.session_id),
                    Kind::Subagent,
                    state,
                    end,
                )
            }
        })
        .collect()
}

/// When the turn a sub-agent runs, or waits on, began.
async fn started_at(deps: &Deps, item: &Entry) -> Option<i64> {
    let session_id = item.session_id.as_deref()?;
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Ok(Some(turn)) = crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await
    {
        return Some(turn.created_at);
    }
    let foreign = super::ext_turn::get_record(deps, session_id).await;
    foreign.ok().flatten().map(|turn| turn.started_at)
}

/// When the turn that runs in the session began; `None` while none does, or when that
/// can't be read.
async fn running_since(deps: &Deps, session_id: &str) -> Option<i64> {
    let running = running(deps, session_id).await;
    running.unwrap_or_else(|error| {
        tracing::warn!(session_id, %error, "could not read whether a turn runs");
        None
    })
}

/// When the turn that runs in the session began; `None` while none does.
pub(super) async fn running(deps: &Deps, session_id: &str) -> Result<Option<i64>, HarnessError> {
    let turn = last_turn(deps, session_id).await?;
    Ok(turn.filter(|turn| turn.runs).map(|turn| turn.began_at))
}

#[derive(Debug, Clone, Copy)]
struct LastTurn {
    began_at: i64,
    runs: bool,
}

/// The session's last turn, in whichever harness: one that moved has a record of both.
async fn last_turn(deps: &Deps, session_id: &str) -> Result<Option<LastTurn>, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let (own, foreign) = tokio::try_join!(
        crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout),
        super::ext_turn::get_record(deps, session_id)
    )?;
    let own = own.map(|turn| LastTurn {
        began_at: turn.created_at,
        runs: !turn.status.is_terminal(),
    });
    let foreign = foreign.map(|turn| LastTurn {
        began_at: turn.started_at,
        runs: !turn.status.is_terminal(),
    });
    let turns = own.into_iter().chain(foreign);
    Ok(turns.max_by_key(|turn| (turn.runs, turn.began_at)))
}

/// Whether `b` still has to tell the agent something. A child's report is not among
/// them, the child itself is listed.
fn tells(b: &Binding, session_id: &str) -> bool {
    b.target.function_id == crate::functions::SEND_ID
        && notified_session(b) == session_id
        && !b.is_spent()
        && crate::child_report::mode(b).is_none()
}

fn observer_entry_id(b: &Binding) -> String {
    format!("observer:{}", b.id)
}

/// What the agent observes to be told: a one-shot is waited for, any other tells it
/// again and again.
fn observers(session_id: &str, bindings: &[Binding], now: i64) -> Vec<Entry> {
    let entry = |b: &Binding| {
        let source = b.source.as_ref();
        let is_timer = source.is_some_and(|s| s.function_id == crate::timer::ON_TIMER_FN);
        let at = source.and_then(|s| s.args.as_ref()?["at"].as_i64());
        let until_ms = at.filter(|_| is_timer).or(b.lifecycle.expires_at);
        let state = if until_ms.is_some_and(|until| until + OVERDUE_MS < now) {
            State::Stuck
        } else if b.lifecycle.once {
            State::Waiting
        } else {
            State::Running
        };
        let kind = if is_timer {
            Kind::Timer
        } else {
            Kind::Observer
        };
        // Another session's observer is that session's to remove.
        let end = (b.owner.session_id == session_id).then(|| End::Observer(b.id.clone()));
        Entry {
            title: (b.event_action().or_else(|| binding_label(b))).map(str::to_string),
            since_ms: Some(b.created_at),
            until_ms,
            ..Entry::new(observer_entry_id(b), kind, state, end)
        }
    };
    let telling = bindings.iter().filter(|b| tells(b, session_id));
    telling.map(entry).collect()
}

/// A card of this chat, or, in the conversation at the top, of any sub-agent below it:
/// the chats `harness::on-waiting-changed` can name when the card goes.
fn for_person(session_id: &str, card: &needs_you::Item) -> Option<Entry> {
    let is_here = card.session_id == session_id || card.root_session_id == session_id;
    let kind = match card.kind {
        ItemKind::Permission | ItemKind::Approval => Kind::Approval,
        ItemKind::Question => Kind::Question,
        ItemKind::Action => Kind::Action,
        _ => Kind::Person,
    };
    is_here.then(|| Entry {
        title: Some(card.summary.clone()),
        since_ms: Some(card.since_ms),
        session_id: Some(card.session_id.clone()),
        ..Entry::new(card.id.clone(), kind, State::NeedsYou, None)
    })
}

// No `deny_unknown_fields`: the engine injects `_caller_worker_id`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct WaitingStopRequest {
    pub session_id: String,
    /// The entry's `id`.
    pub id: String,
    /// The person was asked, and said yes. An entry with `ask_first` is not stopped
    /// without it.
    #[serde(default)]
    pub asked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WaitingStopResponse {
    /// False when the chat does not wait for it any more. When that could not be read, the
    /// call fails as `unread`.
    pub stopped: bool,
}

pub async fn stop(
    deps: &Deps,
    req: WaitingStopRequest,
) -> Result<WaitingStopResponse, HarnessError> {
    let session_id = req.session_id;
    // Only what this chat's list names: an id alone reaches no other chat.
    let listed = Box::pin(list(
        deps,
        ListRequest {
            session_id: session_id.clone(),
        },
    ))
    .await?;
    let Some(entry) = listed.items.into_iter().find(|item| item.id == req.id) else {
        if listed.unknown.iter().any(|part| part.holds(&req.id)) {
            return Err(HarnessError::rejected(
                "unread",
                "Whether it still runs could not be read just now. Try again.",
                json!({ "id": req.id, "unknown": listed.unknown }),
            ));
        }
        return Ok(WaitingStopResponse { stopped: false });
    };
    if entry.ask_first && !req.asked {
        return Err(HarnessError::rejected(
            "ask_first",
            "Something may end with it that iii did not start. Ask the person first.",
            json!({ "id": entry.id }),
        ));
    }
    let Some(end) = entry.end else {
        return Err(HarnessError::InvalidRequest(format!(
            "{} cannot be stopped from here",
            entry.id
        )));
    };
    let call = |namespace, id: String, payload| async move {
        ask(deps, namespace, &id, payload, STOP_TIMEOUT_MS).await
    };
    let stopped = match end {
        End::Agent(session_id) => {
            let req = StopRequest {
                session_id,
                // As the console's Stop of a sub-agent: a deadline starts it no more. What
                // it observes still does when it comes, a timer too.
                quiet_deadlines: true,
                ..Default::default()
            };
            Box::pin(super::stop::handle(deps, req)).await?.stopping
        }
        End::Observer(observer_id) => {
            let req = ObserversDisposeRequest {
                observer_id,
                session_id: Some(session_id.clone()),
            };
            observers_list::dispose_quietly(deps, req).await?.removed
        }
        End::Job {
            namespace,
            session_id,
            id,
        } => {
            // The person's, as from the Chat: the agent then hears that they did it.
            let payload = json!({ "session_ids": [session_id], "id": id });
            match call(namespace, "shell::background::stop".into(), payload).await {
                Ok(_) => true,
                // It ended since the list was read.
                Err(error) if has_ended(&error) => false,
                Err(error) => return Err(error),
            }
        }
        End::Server(id) => {
            let payload = json!({ "id": id, "asked": req.asked });
            call(None, "shell::servers::stop".into(), payload).await?["state"] == "stopped"
        }
        End::Background { harness, id } => {
            let payload = json!({ "session_id": session_id, "id": id });
            call(
                None,
                format!("{harness}{}", BACKGROUND_SUFFIXES[2]),
                payload,
            )
            .await?;
            true
        }
    };
    // A worker without an event for its commands does not ring.
    deps.events.emit_waiting_changed([&*session_id]).await;
    Ok(WaitingStopResponse { stopped })
}

/// Whether a shell refused to stop a job because nothing of it runs any more.
fn has_ended(error: &HarnessError) -> bool {
    let said = error.to_string();
    said.contains("already ended") || said.contains("no such background job")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    pub(super) const NOW: i64 = 1_800_000_000_000;

    pub(super) fn observer(id: &str, change: impl FnOnce(&mut Value)) -> Binding {
        let mut binding = json!({
            "id": id,
            "source": { "function_id": "workflow::on-run-completed" },
            "owner": { "session_id": "s" },
            "target": { "function_id": crate::functions::SEND_ID },
            "lifecycle": { "once": true },
            "created_at": NOW - 5_000,
        });
        change(&mut binding);
        serde_json::from_value(binding).unwrap()
    }

    pub(super) fn child(id: &str, status: &str) -> SessionLink {
        SessionLink {
            session_id: id.into(),
            parent_session_id: "s".into(),
            parent_turn_id: None,
            status: Some(status.into()),
            created_at: None,
            name: Some(format!("Agent {id}")),
            read_only: false,
        }
    }

    fn report_on(parent: &str, child: &str, mode: &str) -> Binding {
        observer(&format!("cr_{child}"), |b| {
            b["owner"]["session_id"] = json!(parent);
            b["source"] = json!({
                "function_id": crate::child_report::SOURCE_ID,
                "args": { "session_id": child, "report": mode },
            });
        })
    }

    pub(super) fn states(entries: &[Entry]) -> Vec<(&str, State)> {
        entries.iter().map(|e| (&*e.id, e.state)).collect()
    }

    // Prevents: "waiting" said of an agent nobody waits for, and one that waits itself
    // missing from its parent's list.
    #[test]
    fn a_sub_agent_is_waited_for_when_its_report_is() {
        let bindings = [
            report_on("s", "a", "all"),
            report_on("s", "b", "failures"),
            report_on("s", "c", "all"),
            // `c` has ended its turn and waits for its own sub-agent.
            report_on("c", "deep", "all"),
            report_on("s", "d", "all"),
            observer("timer", |b| b["owner"]["session_id"] = json!("e")),
        ];
        let children = [
            child("a", "working"),
            child("b", "working"),
            child("c", "done"),
            // Its report is on the way.
            child("d", "done"),
            // It ended its turn and waits for a timer: no stop would end that.
            child("e", "done"),
            SessionLink {
                read_only: true,
                ..child("f", "working")
            },
        ];

        let entries = subagents("s", &bindings, &children);

        assert_eq!(
            states(&entries),
            [
                ("agent:a", State::Waiting),
                ("agent:b", State::Running),
                ("agent:c", State::Waiting),
                ("agent:e", State::Running),
                ("agent:f", State::Waiting)
            ]
        );
        let stoppable: Vec<bool> = entries.iter().map(|entry| entry.can_stop).collect();
        assert_eq!(stoppable, [true, true, true, false, false]);
        assert_eq!(entries[0].title.as_deref(), Some("Agent a"));
        assert_eq!(entries[0].session_id.as_deref(), Some("a"));
    }

    // Prevents: a child listed twice, another chat's observer in the list, and one that
    // is overdue looking as if all were well.
    #[test]
    fn an_observer_says_what_it_waits_for_and_when_it_is_overdue() {
        let bindings = [
            report_on("s", "a", "all"),
            observer("named", |b| {
                b["dedup_key"] = json!({ "action": "the build is done", "label": "build" });
                b["lifecycle"]["expires_at"] = json!(NOW + 1);
            }),
            observer("timer", |b| {
                b["source"] = json!({
                    "function_id": crate::timer::ON_TIMER_FN, "args": { "at": NOW + 60_000 }
                });
            }),
            observer("again", |b| b["lifecycle"]["once"] = json!(false)),
            observer("late", |b| {
                b["lifecycle"]["expires_at"] = json!(NOW - OVERDUE_MS - 1);
            }),
            observer("elsewhere", |b| {
                b["target"]["payload"] = json!({ "session_id": "other" });
            }),
            observer("a call", |b| {
                b["target"]["function_id"] = json!("state::set")
            }),
        ];

        let entries = observers("s", &bindings, NOW);

        assert_eq!(
            states(&entries),
            [
                ("observer:named", State::Waiting),
                ("observer:timer", State::Waiting),
                ("observer:again", State::Running),
                ("observer:late", State::Stuck)
            ]
        );
        assert_eq!(entries[0].title.as_deref(), Some("the build is done"));
        assert_eq!(entries[1].kind, Kind::Timer);
        assert_eq!(entries[1].until_ms, Some(NOW + 60_000));
        assert!(entries.iter().all(|entry| entry.can_stop));
    }

    // Prevents: a sub-agent's question found nowhere in the chat that started it.
    #[test]
    fn a_card_counts_in_its_chat_and_above_it() {
        let card = json!({
            "id": "ny_q_1_a.q", "revision": 1, "kind": "question", "session_id": "a",
            "root_session_id": "s", "parent_session_id": "s", "ref": { "question_id": "q" },
            "since_ms": NOW, "harness": "iii", "summary": "Which tree?", "risk": "normal",
        });
        let card: needs_you::Item = serde_json::from_value(card).unwrap();

        for session_id in ["s", "a"] {
            let entry = for_person(session_id, &card).unwrap();
            assert_eq!((entry.kind, entry.state), (Kind::Question, State::NeedsYou));
            assert_eq!(entry.session_id.as_deref(), Some("a"));
            assert!(!entry.can_stop);
        }
        assert_eq!(for_person("other", &card), None);
    }
}
