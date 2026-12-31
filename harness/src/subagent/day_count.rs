//! After `max_children_per_day` sub-agents in 24 hours the person is asked.
//!
//! What counts is a new sub-agent chat, whatever harness runs it, and it
//! counts for the whole tree: one row per top chat ([`SCOPE`]), so a child
//! has no count of its own. A place is taken before the chat is made, in one
//! compare-and-set, and given back when the start fails.
//!
//! At the limit the call is held ([`Admitted::Held`]) and the person gets one
//! card ([`ask`]), in the chat whose agent asked. Whatever else the tree wants
//! to start meanwhile waits behind it, without a card, and follows its answer.
//! The yes makes room for starts and nothing else: the guards and
//! approval-gate judge each spawn as before, and before this.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ChildIds, is_error, named_by_task, request_targets_reusable_session, spawn_from_turn};
use crate::ask::{AskAbout, AskClass, AskOption, AskQuestion, AskRequest, CardObjects};
use crate::ask_store::{Entry, WithdrawReason, WithdrawRequest};
use crate::call::ResultData;
use crate::config::WorkerConfig;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::SPAWN_ID;
use crate::functions::spawn::SpawnRequest;
use crate::types::content::ContentBlock;
use crate::types::message::AgentMessage;
use crate::types::turn::{CallState, TurnRecord, TurnStatus};

/// One [`Count`] per top chat, by its session id.
pub const SCOPE: &str = "harness_spawn_count";
/// `deliver_to` of the cards: the answer comes back here, to no worker.
pub const DELIVER_TO: &str = SPAWN_ID;
/// Who holds a call that waits here.
const HOLDER: &str = "harness::spawn::day-count";
/// The same for a call the person had allowed in approval-gate before: it
/// stays allowed there ([`approved_in_gate`]).
const HOLDER_APPROVED: &str = "harness::spawn::day-count::approved";

const WINDOW_MS: i64 = 24 * 60 * 60 * 1_000;
/// Tries of a compare-and-set against other processes; this one's own
/// changes take turns.
const ATTEMPTS: usize = 8;

const ONLY_THIS: &str = "Only this one";
const NO: &str = "Don't start it";
const REFUSED: &str = "The person said no to starting more sub-agents in this chat. Work with the \
    sub-agents you have, and do not try to start another one unless the person asks for it.";

/// What the day's count says to a spawn from a turn.
pub enum Admitted {
    /// For [`start`].
    Goes(Goes),
    /// It waits for the person: once its hold is stored, [`ask`].
    Held(Held),
}

/// A spawn that may start.
pub struct Goes {
    /// It has a place, given back when it does not start.
    counted: Option<Call>,
    released_by_gate: bool,
}

/// A spawn that waits.
pub struct Held {
    /// The holder to keep on its checkpoint.
    pub by: &'static str,
    /// `None` behind another call's card.
    card: Option<Card>,
}

/// What a card says besides the call it is about.
struct Card {
    call: Call,
    /// [`Count::told`].
    told: Option<usize>,
    limit: usize,
}

/// Whether a held call waits here.
pub fn holds(held_by: &str) -> bool {
    matches!(held_by, HOLDER | HOLDER_APPROVED)
}

/// Whether a held call was allowed by the person in approval-gate: that gate
/// released it, or had before it came to wait here.
pub fn approved_in_gate(held_by: &str) -> bool {
    matches!(held_by, crate::hooks::APPROVAL_GATE_ID | HOLDER_APPROVED)
}

/// The setting; 0 is off.
fn limit(cfg: &WorkerConfig) -> Option<usize> {
    (cfg.max_children_per_day > 0).then_some(cfg.max_children_per_day as usize)
}

/// A spawn call that takes a place, or waits for one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Call {
    session_id: String,
    turn_id: String,
    call_id: String,
    /// What the person reads the sub-agent as.
    name: String,
}

impl Call {
    fn key(&self) -> String {
        key(&self.turn_id, &self.call_id)
    }

    fn question_id(&self) -> String {
        question_id(&self.turn_id, &self.call_id)
    }
}

/// Call ids are unique in their turn only.
fn key(turn_id: &str, call_id: &str) -> String {
    format!("{turn_id}/{call_id}")
}

fn question_id(turn_id: &str, call_id: &str) -> String {
    crate::ids::function_result_entry_id(turn_id, call_id).replacen("e_", "sp_", 1)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Start {
    at_ms: i64,
    /// [`Call::key`].
    call: String,
}

/// What a tree started in the last 24 hours, and what waits to start.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Count {
    /// Counted against the limit, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    started: Vec<Start>,
    /// Before the person's last "Start up to … more": the card still tells
    /// them, the limit no longer counts them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    before_yes: Vec<Start>,
    /// The call whose card is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    asking: Option<Call>,
    /// Behind that card, in order. Empty while nobody is asked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    waiting: Vec<Call>,
    /// The person said no to these. A harness that dies before a call has its
    /// refusal finds it here, however long it was away: they go with the next
    /// no, once they wait no more ([`settle`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    refused: Vec<Call>,
    /// The row could not be read then, so what came before is unknown: every
    /// start asks until the person says yes to more, or 24 hours went by.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unknown_since: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Taken,
    /// The person is to be asked about this call.
    Asks,
    /// Another call's card is open.
    Waits,
    /// The person said no to it.
    Refused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    /// Up to so many, as the card said.
    More(usize),
    OnlyThis,
    No,
}

/// What follows from a change, for the calls that waited.
#[derive(Debug, Default, PartialEq, Eq)]
struct Next {
    /// They have their place.
    go: Vec<Call>,
    /// They end with the person's no.
    end: Vec<Call>,
    /// Asked about now, and how many starts to tell ([`Count::told`]).
    ask: Option<(Call, Option<usize>)>,
    /// Its card asks about nothing any more.
    moot: Option<Call>,
}

impl Count {
    fn read(stored: &Value, now: i64) -> Self {
        let mut count = if stored.is_null() {
            Self::default()
        } else {
            serde_json::from_value(stored.clone()).unwrap_or_else(|error| {
                tracing::warn!(%error, "unreadable count of started sub-agents; the person is asked");
                Self {
                    unknown_since: Some(now),
                    ..Self::default()
                }
            })
        };
        let since = now - WINDOW_MS;
        count.started.retain(|start| start.at_ms > since);
        count.before_yes.retain(|start| start.at_ms > since);
        count.unknown_since = count.unknown_since.filter(|at| *at > since);
        count
    }

    /// How many the last 24 hours had; `None` when that is not known.
    fn told(&self) -> Option<usize> {
        let known = self.started.len() + self.before_yes.len();
        self.unknown_since.is_none().then_some(known)
    }

    fn has_place(&self, key: &str) -> bool {
        self.started
            .iter()
            .chain(&self.before_yes)
            .any(|start| start.call == key)
    }

    fn has_room(&self, limit: usize) -> bool {
        self.unknown_since.is_none() && self.started.len() < limit
    }

    fn put(&mut self, call: &Call, now: i64) {
        self.started.push(Start {
            at_ms: now,
            call: call.key(),
        });
    }

    /// A place for `call`, or its turn to ask or to wait. The same call again
    /// (a step run twice, a release) gets the same.
    fn take(&mut self, call: &Call, limit: usize, now: i64) -> Place {
        if self.has_place(&call.key()) {
            return Place::Taken;
        }
        if self.refused.iter().any(|no| no.key() == call.key()) {
            return Place::Refused;
        }
        match &self.asking {
            Some(asking) if asking.key() == call.key() => return Place::Asks,
            Some(_) => {
                if !self.waiting.iter().any(|w| w.key() == call.key()) {
                    self.waiting.push(call.clone());
                }
                return Place::Waits;
            }
            None => {}
        }
        if self.has_room(limit) {
            self.put(call, now);
            return Place::Taken;
        }
        self.asking = Some(call.clone());
        Place::Asks
    }

    fn give_back(&mut self, key: &str) {
        self.started.retain(|start| start.call != key);
        self.before_yes.retain(|start| start.call != key);
    }

    /// The person's answer to `call`'s card.
    fn answer(
        &mut self,
        call: &Call,
        said: Said,
        limit: usize,
        now: i64,
        stopping: impl Fn(&Call) -> bool,
    ) -> Next {
        let mut next = Next::default();
        if self.has_place(&call.key()) {
            // The answer is delivered again: it goes, and raises nothing twice.
            next.go.push(call.clone());
            return next;
        }
        let was_asked = self.asking.as_ref().is_some_and(|a| a.key() == call.key());
        match said {
            Said::More(offered) => {
                // Room for as many as the card said, or for what the limit
                // has left when it was raised meanwhile.
                let stay = limit.saturating_sub(offered);
                let before = self.started.len().saturating_sub(stay);
                self.before_yes.extend(self.started.drain(..before));
                self.unknown_since = None;
                // Another card is open only beside one asked while the count
                // could not be read: the yes is for both.
                next.moot = self.asking.take().filter(|_| !was_asked);
                let waited = std::mem::take(&mut self.waiting);
                self.put(call, now);
                next.go.push(call.clone());
                self.waiting = next.moot.iter().cloned().chain(waited).collect();
            }
            Said::OnlyThis => {
                self.put(call, now);
                next.go.push(call.clone());
            }
            Said::No => {
                next.end.push(call.clone());
                if was_asked {
                    next.end.append(&mut self.waiting);
                }
                for no in &next.end {
                    if !self.refused.iter().any(|known| known.key() == no.key()) {
                        self.refused.push(no.clone());
                    }
                }
            }
        }
        if was_asked {
            self.asking = None;
        }
        self.go_on(limit, now, stopping, &mut next);
        next
    }

    /// These calls wait no more. A place they have stays theirs: one that
    /// started counts, however often its answer is delivered.
    fn leave(
        &mut self,
        keys: &BTreeSet<String>,
        limit: usize,
        now: i64,
        stopping: impl Fn(&Call) -> bool,
    ) -> Next {
        let mut next = Next::default();
        self.asking = self.asking.take().filter(|a| !keys.contains(&a.key()));
        self.waiting.retain(|w| !keys.contains(&w.key()));
        self.go_on(limit, now, stopping, &mut next);
        next
    }

    /// With nobody asked, those that wait go on in order: into the room there
    /// is, then the first without any is asked about. One whose turn is being
    /// stopped ends with it.
    fn go_on(&mut self, limit: usize, now: i64, stopping: impl Fn(&Call) -> bool, next: &mut Next) {
        while self.asking.is_none() && !self.waiting.is_empty() {
            let call = self.waiting.remove(0);
            if stopping(&call) {
                continue;
            }
            if self.has_room(limit) {
                self.put(&call, now);
                next.go.push(call);
            } else {
                next.ask = Some((call.clone(), self.told()));
                self.asking = Some(call);
            }
        }
    }
}

/// Change the count of `root` in one step, whoever else does.
async fn change<T>(
    deps: &Deps,
    root: &str,
    edit: impl Fn(&mut Count, i64) -> T,
) -> Result<T, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let _turn = deps.locks.guard(&format!("spawn-count:{root}")).await;
    for _ in 0..ATTEMPTS {
        let before = crate::state::state_get(&deps.iii, SCOPE, root, timeout).await?;
        let now = AgentMessage::now_ms();
        let mut count = Count::read(&before, now);
        let out = edit(&mut count, now);
        let after = if count == Count::default() {
            Value::Null
        } else {
            let mut row = serde_json::to_value(&count)
                .map_err(|e| HarnessError::State(format!("spawn count serialize: {e}")))?;
            // For [`delete`]: a listed row does not say its key.
            row["root"] = json!(root);
            row
        };
        if after == before {
            return Ok(out);
        }
        let expected = (!before.is_null()).then_some(before);
        if crate::state::cas_value(&deps.iii, SCOPE, root, expected, after, timeout)
            .await?
            .is_none()
        {
            return Ok(out);
        }
    }
    Err(HarnessError::State(format!(
        "the spawn count of {root} kept changing"
    )))
}

/// A chat was deleted: its count goes with it, and what it still wanted to
/// start holds up nobody in the tree it was part of.
pub async fn delete(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    // By the rows: a deleted chat no longer says which tree it was in.
    let rows: Vec<Value> = crate::state::list_values(&deps.iii, SCOPE, timeout).await?;
    for row in rows {
        let Some(root) = row["root"].as_str().filter(|root| *root != session_id) else {
            continue;
        };
        let count = Count::read(&row, AgentMessage::now_ms());
        let wants = count.asking.iter().chain(&count.waiting);
        let keys: BTreeSet<String> = wants
            .filter(|call| call.session_id == session_id)
            .map(Call::key)
            .collect();
        if !keys.is_empty() {
            let (next, limit) = leave_in(deps, root, &keys).await?;
            follow(deps, next, limit).await;
        }
    }
    let _turn = deps.locks.guard(&format!("spawn-count:{session_id}")).await;
    // The delete is a compare-and-set write: an absent key would get a null row.
    if crate::state::state_get(&deps.iii, SCOPE, session_id, timeout)
        .await?
        .is_null()
    {
        return Ok(());
    }
    crate::state::state_delete(&deps.iii, SCOPE, session_id, timeout).await
}

/// Take calls out of the count of `root`: what follows for the others.
async fn leave_in(
    deps: &Deps,
    root: &str,
    keys: &BTreeSet<String>,
) -> Result<(Next, usize), HarnessError> {
    let cfg = deps.cfg().await;
    let limit = limit(&cfg).unwrap_or(usize::MAX);
    let next = change(deps, root, |count, now| {
        count.leave(keys, limit, now, |c| deps.cancels.is_fired(&c.turn_id))
    })
    .await?;
    Ok((next, limit))
}

async fn root_of(deps: &Deps, session_id: &str) -> Result<String, HarnessError> {
    crate::functions::metrics::resolve_root(deps, session_id).await
}

/// The new sub-agent chat a spawn would start, by the name the person reads.
/// `None` when it starts none: [`spawn_from_turn`] refuses it, or it is
/// another task for a sub-agent that exists.
async fn new_chat(
    deps: &Deps,
    cfg: &WorkerConfig,
    parent: &TurnRecord,
    arguments: &Value,
    released_by_gate: bool,
) -> Option<String> {
    let req: SpawnRequest = serde_json::from_value(arguments.clone()).ok()?;
    if let Some(harness) = crate::delegation::foreign_harness(&req) {
        crate::delegation::admit(deps, parent, &req, harness, released_by_gate).ok()?;
    }
    // At `max_children` only a sub-agent that exists gets a task.
    if parent.depth + 1 > cfg.max_depth
        || parent.created_child_session_count() as u32 >= cfg.max_children
        || matches!(
            request_targets_reusable_session(deps, parent, &req).await,
            Ok(true) | Err(HarnessError::InvalidRequest(_))
        )
    {
        return None;
    }
    let mut task = crate::functions::send::normalize_message(req.task.clone()).ok()?;
    let named = req
        .display
        .map(|display| display.name.trim().to_string())
        .filter(|name| !name.is_empty())
        .or_else(|| named_by_task(&ContentBlock::join_text(task.content_mut())).map(|d| d.name));
    let name = named.unwrap_or_else(|| "a sub-agent".into());
    Some(name.chars().take(super::DISPLAY_NAME_CHARS).collect())
}

/// Whether a spawn may start, or waits for the person at the limit. Nothing is
/// started or asked yet: the caller stores first what becomes of the call.
/// `held_by`: who released it, for a call that was held.
pub async fn admit(
    deps: &Deps,
    parent: &TurnRecord,
    call_id: &str,
    arguments: &Value,
    held_by: Option<&str>,
) -> Result<Admitted, ResultData> {
    let released_by_gate = held_by.is_some_and(approved_in_gate);
    let by = if released_by_gate {
        HOLDER_APPROVED
    } else {
        HOLDER
    };
    let goes = |counted| {
        Ok(Admitted::Goes(Goes {
            counted,
            released_by_gate,
        }))
    };
    let refused = || Err(is_error(crate::deferred::DENIED, REFUSED.into()));
    // Before the limit, which may be off by now: a no stays one.
    if held_by.is_some_and(holds) {
        match is_refused(deps, parent, call_id).await {
            Ok(false) => {}
            Ok(true) => return refused(),
            Err(error) => {
                tracing::warn!(session_id = %parent.session_id, %error, "could not read what the person said about a spawn; it waits on");
                return Ok(Admitted::Held(Held { by, card: None }));
            }
        }
    }
    let cfg = deps.cfg().await;
    let name = match limit(&cfg) {
        Some(_) => new_chat(deps, &cfg, parent, arguments, released_by_gate).await,
        None => None,
    };
    let (Some(limit), Some(name)) = (limit(&cfg), name) else {
        return goes(None);
    };
    let call = Call {
        session_id: parent.session_id.clone(),
        turn_id: parent.turn_id.clone(),
        call_id: call_id.to_string(),
        name,
    };
    let taken = async {
        let root = root_of(deps, &call.session_id).await?;
        change(deps, &root, |count, now| {
            (count.take(&call, limit, now), count.told())
        })
        .await
    }
    .await;
    let (place, told) = taken.unwrap_or_else(|error| {
        tracing::warn!(session_id = %call.session_id, %error, "could not count the sub-agents started; the person is asked");
        (Place::Asks, None)
    });
    match place {
        Place::Taken => goes(Some(call)),
        Place::Refused => refused(),
        Place::Waits => Ok(Admitted::Held(Held { by, card: None })),
        Place::Asks => {
            // Answered already, and a restart came before the count took it in.
            let card = crate::ask_store::find(deps, &call.session_id, &call.question_id()).await;
            if let Ok(Some(card)) = card
                && !card.is_open()
            {
                let said = said(&card);
                if let Err(error) = settle(deps, &call, said).await {
                    tracing::warn!(session_id = %call.session_id, %error, "an answer about sub-agents is not in the count");
                }
                return match said {
                    Said::No => refused(),
                    Said::More(_) | Said::OnlyThis => goes(Some(call)),
                };
            }
            let card = Some(Card { call, told, limit });
            Ok(Admitted::Held(Held { by, card }))
        }
    }
}

async fn is_refused(deps: &Deps, parent: &TurnRecord, call_id: &str) -> Result<bool, HarnessError> {
    let own = key(&parent.turn_id, call_id);
    let root = root_of(deps, &parent.session_id).await?;
    change(deps, &root, |count, _| {
        count.refused.iter().any(|no| no.key() == own)
    })
    .await
}

/// [`spawn_from_turn`] of a call [`admit`] let go.
pub async fn start(
    deps: &Deps,
    parent: &TurnRecord,
    call_id: &str,
    arguments: &Value,
    goes: Goes,
) -> Result<ChildIds, ResultData> {
    let Goes {
        counted,
        released_by_gate,
    } = goes;
    let stopping = match &counted {
        Some(_) => crate::delegation::stopping(deps, parent),
        None => Ok(()),
    };
    let started = match stopping {
        Ok(()) => spawn_from_turn(deps, parent, call_id, arguments, released_by_gate).await,
        Err(error) => Err(is_error(error.code(), error.to_string())),
    };
    if let Some(call) = counted
        && !matches!(&started, Ok(child) if !child.reused)
    {
        give_back(deps, &call).await;
    }
    started
}

/// Ask the person about a call that waits, unless another card is open. Only
/// once its hold is stored: an answer has to find it.
pub async fn ask(deps: &Deps, held: Held) {
    let Some(card) = held.card else {
        return;
    };
    let call = &card.call;
    match open_card(deps, &card).await {
        Ok(entry) if entry.is_open() => {}
        // Answered since: run again, it follows the answer.
        Ok(_) => decide(deps, call, None),
        Err(error) => {
            leave(deps, &call.session_id, &call.turn_id, [&*call.call_id]).await;
            let message = format!(
                "The person has to allow more sub-agents today, and could not be asked: {error}"
            );
            decide(deps, call, Some(("harness/spawn_not_asked", &message)));
        }
    }
}

/// What becomes of the call could not be stored: it has no place, and holds
/// up no other. The caller holds the session's lock.
pub async fn forget(deps: &Deps, record: &TurnRecord, call_id: &str) {
    give_back(deps, &call_in(record, call_id)).await;
    leave(deps, &record.session_id, &record.turn_id, [call_id]).await;
}

fn call_in(record: &TurnRecord, call_id: &str) -> Call {
    Call {
        session_id: record.session_id.clone(),
        turn_id: record.turn_id.clone(),
        call_id: call_id.into(),
        name: String::new(),
    }
}

async fn give_back(deps: &Deps, call: &Call) {
    let given = async {
        let root = root_of(deps, &call.session_id).await?;
        change(deps, &root, |count, _| count.give_back(&call.key())).await
    }
    .await;
    if let Err(error) = given {
        tracing::warn!(session_id = %call.session_id, %error, "a sub-agent that did not start stays counted");
    }
}

fn sub_agents(n: usize) -> String {
    format!("{n} sub-agent{}", if n == 1 { "" } else { "s" })
}

/// The card of a call in its chat, or the one it has already.
async fn open_card(deps: &Deps, card: &Card) -> Result<Entry, HarnessError> {
    let &Card {
        ref call,
        told,
        limit,
    } = card;
    let (question, plain) = match told {
        Some(n) => (
            format!(
                "This chat and its sub-agents started {} in the last 24 hours. Start more?",
                sub_agents(n)
            ),
            format!(
                "Start more sub-agents ({} in the last 24 hours)",
                sub_agents(n)
            ),
        ),
        None => (
            "iii can't tell how many sub-agents this chat and its sub-agents started in the last \
             24 hours. Start more?"
                .to_string(),
            "Start more sub-agents (how many there were today is not known)".to_string(),
        ),
    };
    let more = format!("Start up to {limit} more");
    // `kind` is what a client goes by, and what `said` reads the answer from.
    let choices = [
        (
            "more",
            more.as_str(),
            "allow_always",
            "In the next 24 hours, without asking again".to_string(),
        ),
        ("only_this", ONLY_THIS, "allow_once", call.name.clone()),
        (
            "deny",
            NO,
            "deny",
            "The agent goes on with the sub-agents it has".to_string(),
        ),
    ];
    let card = json!({
        "v": 2,
        "kind": "function",
        "kind_label": "Sub-agents",
        "tool": SPAWN_ID,
        "plain": plain,
        "details": { "input": call.name },
        "risk": { "level": "normal", "marks": [] },
        "choices": choices.iter().map(|(id, label, kind, _)| {
            json!({ "id": id, "label": label, "kind": kind })
        }).collect::<Vec<_>>(),
        // What "more" allows, whatever the limit is once it is answered.
        "more": limit,
        "always": "none",
        "request_id": call.call_id,
        "tool_use_id": call.call_id,
        "asked_ms": AgentMessage::now_ms(),
    });
    let request = AskRequest {
        questions: vec![AskQuestion {
            header: "Sub-agents".into(),
            question,
            multi_select: false,
            options: choices
                .into_iter()
                .map(|(_, label, _, description)| AskOption {
                    label: label.into(),
                    description: Some(description),
                    recommended: false,
                })
                .collect(),
            free_text: false,
        }],
        about: AskAbout {
            class: AskClass::ExternalCost,
            why: Some(format!("The agent wants to start “{}”.", call.name)),
            ..AskAbout::default()
        },
        expires_in_min: None,
        on_expiry: Default::default(),
    };
    let card = CardObjects {
        permission: card.as_object().cloned(),
        ..CardObjects::default()
    };
    crate::ask_store::accept_card(
        deps,
        &call.session_id,
        &call.turn_id,
        &call.question_id(),
        &request,
        &card,
        Some(DELIVER_TO.into()),
    )
    .await
}

/// What a card that takes no answer any more was answered with. Skipped,
/// cleared or withdrawn is no yes.
fn said(card: &Entry) -> Said {
    let kind = card.permission_choice().and_then(|c| c["kind"].as_str());
    match kind {
        Some("allow_always") => {
            let offered = card.card.permission.as_ref().and_then(|p| p.get("more"));
            Said::More(offered.and_then(Value::as_u64).unwrap_or(0) as usize)
        }
        Some("allow_once") => Said::OnlyThis,
        _ => Said::No,
    }
}

/// The person answered a card of [`open_card`]. `false`: its call waits no
/// more. An error is tried again.
pub(crate) async fn answered(deps: &Deps, card: &Entry) -> Result<bool, HarnessError> {
    let Some(call) = call_of(card) else {
        return Ok(false);
    };
    if !crate::deferred::waits(deps, &call.session_id, &call.turn_id, &call.call_id).await? {
        leave(deps, &call.session_id, &call.turn_id, [&*call.call_id]).await;
        return Ok(false);
    }
    settle(deps, &call, said(card)).await?;
    Ok(true)
}

async fn settle(deps: &Deps, call: &Call, said: Said) -> Result<(), HarnessError> {
    let root = root_of(deps, &call.session_id).await?;
    let cfg = deps.cfg().await;
    let limit = limit(&cfg).unwrap_or(usize::MAX);
    let mut over = BTreeSet::new();
    if said == Said::No {
        for no in change(deps, &root, |count, _| count.refused.clone()).await? {
            // One that can't be looked up stays: this no does not depend on it.
            let waits = crate::deferred::waits(deps, &no.session_id, &no.turn_id, &no.call_id);
            if matches!(waits.await, Ok(false)) {
                over.insert(no.key());
            }
        }
    }
    let next = change(deps, &root, |count, now| {
        count.refused.retain(|no| !over.contains(&no.key()));
        count.answer(call, said, limit, now, |c| {
            deps.cancels.is_fired(&c.turn_id)
        })
    })
    .await?;
    follow(deps, next, limit).await;
    Ok(())
}

/// A card was withdrawn or cleared without an answer: as a no, or its call,
/// and all that wait behind it, would wait for good. In a task of its own:
/// the turn's end withdraws cards too, under its session's lock.
pub(crate) fn closed(deps: &Deps, card: &Entry) {
    if card.deliver_to.as_deref() != Some(DELIVER_TO) {
        return;
    }
    let (deps, card) = (deps.clone(), card.clone());
    tokio::spawn(async move {
        if let Err(error) = answered(&deps, &card).await {
            tracing::warn!(session_id = %card.session_id, %error, "a spawn whose card was closed still waits");
        }
    });
}

fn call_of(card: &Entry) -> Option<Call> {
    let permission = card.card.permission.as_ref()?;
    Some(Call {
        session_id: card.session_id.clone(),
        turn_id: card.turn_id.clone(),
        call_id: permission.get("tool_use_id")?.as_str()?.to_string(),
        name: String::new(),
    })
}

/// Run a call that waited here again, or end it with `refusal`, as
/// [`crate::deferred::decide`] has it.
fn decide(deps: &Deps, call: &Call, refusal: Option<(&str, &str)>) {
    let (session, turn) = (&call.session_id, &call.turn_id);
    crate::deferred::decide(deps, session, turn, &call.call_id, refusal, false);
}

async fn follow(deps: &Deps, next: Next, limit: usize) {
    for call in next.go {
        decide(deps, &call, None);
    }
    for call in next.end {
        decide(deps, &call, Some((crate::deferred::DENIED, REFUSED)));
    }
    if let Some(call) = next.moot {
        withdraw(deps, &call.session_id, call.question_id()).await;
    }
    let Some((call, told)) = next.ask else {
        return;
    };
    let card = Card { call, told, limit };
    if let Err(error) = open_card(deps, &card).await {
        let call = &card.call;
        // Run again, it asks, or tells its agent that nobody could be asked.
        tracing::warn!(session_id = %call.session_id, %error, "could not ask about the next sub-agent");
        decide(deps, call, None);
    }
}

/// A turn ends: its calls that wait here start nothing, and the next one that
/// waits in the tree is asked about. The caller holds the session's lock.
pub(crate) async fn turn_ended(deps: &Deps, record: &TurnRecord) {
    let waiting = record.calls.iter().filter(|(_, call)| {
        call.state == CallState::Pending && call.held_by.as_deref().is_some_and(holds)
    });
    let ids: Vec<&str> = waiting.map(|(id, _)| id.as_str()).collect();
    for id in &ids {
        // One may have its place already, and starts no more.
        give_back(deps, &call_in(record, id)).await;
    }
    if !ids.is_empty() {
        leave(deps, &record.session_id, &record.turn_id, ids).await;
    }
}

async fn leave<'a>(
    deps: &Deps,
    session_id: &str,
    turn_id: &str,
    call_ids: impl IntoIterator<Item = &'a str>,
) {
    let calls: Vec<Call> = call_ids
        .into_iter()
        .map(|call_id| Call {
            session_id: session_id.into(),
            turn_id: turn_id.into(),
            call_id: call_id.into(),
            name: String::new(),
        })
        .collect();
    let keys: BTreeSet<String> = calls.iter().map(Call::key).collect();
    let left = async {
        let root = root_of(deps, session_id).await?;
        leave_in(deps, &root, &keys).await
    }
    .await;
    // The count first: a card withdrawn while its call is still the one asked
    // about would read as the person's no to all that wait.
    for call in &calls {
        withdraw(deps, session_id, call.question_id()).await;
    }
    match left {
        Ok((next, limit)) => follow(deps, next, limit).await,
        Err(error) => {
            tracing::warn!(session_id, %error, "could not take a stopped spawn out of the count");
        }
    }
}

/// Most calls that wait have no card, and a card may be closed already.
async fn withdraw(deps: &Deps, session_id: &str, question_id: String) {
    let request = WithdrawRequest {
        session_id: session_id.into(),
        question_id,
        reason: Some(WithdrawReason::TurnStopped),
        detail: None,
    };
    match crate::ask_store::withdraw(deps, request).await {
        Ok(_) | Err(HarnessError::InvalidRequest(_)) => {}
        Err(error) => {
            tracing::warn!(session_id, %error, "could not withdraw a sub-agents card");
        }
    }
}

/// The calls held here that nothing would let go on: a harness that died
/// between an answer and what follows from it. Each spawn is run again, and
/// the count says what becomes of it. One that had been let go already is not
/// run twice: it ends as interrupted ([`crate::deferred::end_interrupted`]).
/// From `records`, at boot and with the sweep.
pub(crate) async fn heal(deps: &Deps, records: &[TurnRecord]) {
    for record in records {
        if record.status != TurnStatus::AwaitingFunctions {
            continue;
        }
        if record.calls.values().any(crate::deferred::is_let_go) {
            crate::deferred::end_interrupted(deps, &record.session_id, &record.turn_id);
        }
        for (call_id, call) in &record.calls {
            if call.state != CallState::Pending || !call.held_by.as_deref().is_some_and(holds) {
                continue;
            }
            match in_good_hands(deps, record, call_id).await {
                Ok(true) => {}
                Ok(false) => {
                    let (session, turn) = (&record.session_id, &record.turn_id);
                    crate::deferred::decide(deps, session, turn, call_id, None, false);
                }
                Err(error) => {
                    tracing::warn!(session_id = %record.session_id, %error, "could not look after a spawn that waits");
                }
            }
        }
    }
}

/// Whether a card the person can answer decides on the call.
async fn in_good_hands(
    deps: &Deps,
    record: &TurnRecord,
    call_id: &str,
) -> Result<bool, HarnessError> {
    let own = key(&record.turn_id, call_id);
    let root = root_of(deps, &record.session_id).await?;
    let (asking, answered) = change(deps, &root, |count, _| {
        let waits = count.waiting.iter().any(|call| call.key() == own);
        let asking = count
            .asking
            .clone()
            .filter(|asking| waits || asking.key() == own);
        let refused = count.refused.iter().any(|no| no.key() == own);
        (asking, refused || count.has_place(&own))
    })
    .await?;
    let Some(asking) = asking else {
        if answered {
            return Ok(false);
        }
        // One asked about while the count could not be read is not in there.
        let own = question_id(&record.turn_id, call_id);
        return has_card(deps, &record.session_id, &own).await;
    };
    if asking.key() != own {
        let (session, turn) = (&asking.session_id, &asking.turn_id);
        if !crate::deferred::waits(deps, session, turn, &asking.call_id).await? {
            // It ended, with its card open or not: the next one is asked about.
            leave(deps, session, turn, [&*asking.call_id]).await;
        }
        return Ok(true);
    }
    has_card(deps, &asking.session_id, &asking.question_id()).await
}

/// Whether that card is open, or being answered: the ask store delivers that
/// answer, again if need be.
async fn has_card(deps: &Deps, session_id: &str, question_id: &str) -> Result<bool, HarnessError> {
    let card = crate::ask_store::find(deps, session_id, question_id).await?;
    Ok(card.is_some_and(|c| c.is_open() || c.state == crate::ask_store::AskState::Answering))
}

#[cfg(test)]
mod tests;
