//! `harness::switch`: move a started chat from one agent harness to another
//! between turns. Every check that could make the move lose something (a
//! running turn, a queued message, an open card, an active observer, a working
//! sub-agent) runs under the session lock, before anything is released or
//! written.
//!
//! [`target`], [`check`] and [`hand_over`] are the whole move. A switch that
//! waits for the chat's next message runs the first two when it is picked, and
//! all three when the message comes ([`super::pending_handover`]).

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::protocol::CallRequest;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::calling_chat;
use crate::clients::SessionClient;
use crate::clients::session::{SET_HARNESS_FN, StoredSession};
use crate::compaction::Running;
use crate::deps::Deps;
use crate::discovery::FunctionsSnapshot;
use crate::error::HarnessError;
use crate::functions::ext_turn::ExtTurnRecord;
use crate::functions::handover_rights::{NeedsYes, Rights};
use crate::functions::harnesses::{
    HarnessEntry, HarnessState, III, RELEASE_SUFFIX, describe_all, find_described, iii_entry,
    namespace_of, registered, session_harness, turn_registered,
};
use crate::functions::pending_handover::{self, EarlierCount, PENDING_KEY, PendingHandover};
use crate::functions::switch_iii;
use crate::handover;
use crate::locks::LockGuard;
use crate::standing_approvals::{self, Standing};
use crate::types::message::AgentMessage;
use crate::types::turn::{FS_SCOPE_KEY, FS_SCOPE_ROOT_KEY, TurnRecord, TurnStatus};

pub const SWITCH_ID: &str = "harness::switch";
pub const SWITCH_DESC: &str = "Internal control-plane: move a started chat to another harness between turns, { session_id, harness, anyway?, confirmed?, when?, model?, thinking_level?, speed?, model_options? } -> { session_id, from, to, pending?, earlier? }. Only from a harness that advertises switch_from to one that advertises switch_to. iii's own loop does both. It uses the picked model, its last model in this chat or the default for new chats. The old agent's worker releases the chat (<namespace>::harness::release, 15 s), its turn record is dropped, the chat takes its new harness and settings, and a harness_switch entry in the transcript says from whom to whom, and once the new agent has read the earlier part, that it is done and how much it got. Refused with target_unavailable, target_cannot_switch, or switch_refused and a reason; a refusal during release leaves the chat on the old harness. A release_failed with worker_gone: true can be repeated with anyway: true, which moves the chat without its old worker. With when: \"next_message\" nothing moves yet: the pick is checked and stored as metadata.pending_handover, and the person's next harness::send hands the chat over and goes to the picked agent; naming the chat's own harness takes the pick back. When leaving iii or switching between ACP agents, the person has to say yes if the new agent may ask less: a switch is refused with switch_refused, reason: \"needs_yes\" and the sentence to show, unless confirmed is the id of its needs_yes { id, sentence }; a pick is stored with pending.needs_yes and refuses the message until the pick comes again with that id. Only the person's own apps may send confirmed. The mode is read again right before the chat moves. An ACP agent that asks for more takes the chat to Manual when it goes to another ACP agent.";

const RELEASE_TIMEOUT_MS: u64 = 15_000;
/// The most of what a worker names that a refusal says.
const WHAT_MAX: usize = 300;
/// Asks the host of the files whether the chat's folder is there.
const STAT_FN: &str = "shell::fs::stat";
/// The per-chat model settings the ADE writes, and the account the old
/// harness's agent ran on (P156): the new harness has its own. A pick for the
/// next message is over once the chat moves, whichever way it does.
const CLEARED_META_KEYS: [&str; 6] = [
    "model",
    "thinking_level",
    "speed",
    "model_options",
    crate::accounts::IN_USE_KEY,
    PENDING_KEY,
];

/// When a switch happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SwitchWhen {
    NextMessage,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
pub struct SwitchRequest {
    /// The chat to move.
    pub session_id: String,
    /// The harness to move it to: an id from harness::harnesses::list.
    pub harness: String,
    /// Move the chat although its old agent's worker is gone and cannot let
    /// go of it: what that agent remembers of the chat is lost. Only after a
    /// `release_failed` refusal with `worker_gone: true`; a worker that runs
    /// is still asked, and its refusal stands.
    #[serde(default)]
    pub anyway: bool,
    /// The person read why the new agent may ask less than the chat does now,
    /// and said yes: the `id` of the `needs_yes` they were shown, in the
    /// refusal of a switch or, with `when`, in `pending`. It counts for that
    /// sentence alone, and only from one of the person's own apps; with `when`,
    /// until another pick is made.
    pub confirmed: Option<String>,
    /// `next_message`: only pick the harness. Everything is checked as for a
    /// switch, but nothing moves until the person's next message, which goes
    /// to the picked harness. The last pick counts, and picking the harness
    /// the chat runs in takes it back. Omit to move the chat now.
    pub when: Option<SwitchWhen>,
    /// With `when`: the model picked for the new harness, as the session's
    /// `metadata.model` holds it (`<provider>::<id>`). Omit for its default.
    pub model: Option<String>,
    /// With `when`: the effort picked with it.
    pub thinking_level: Option<String>,
    /// With `when`: the speed picked with it.
    pub speed: Option<String>,
    /// With `when`: the model's other options, as `metadata.model_options`
    /// holds them.
    pub model_options: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SwitchResponse {
    /// The chat that moved.
    pub session_id: String,
    /// The harness the chat ran in.
    pub from: String,
    /// The harness it runs in now; with `pending`, the one its next message
    /// takes it to.
    pub to: String,
    /// The pick that waits for the next message, as
    /// `metadata.pending_handover` holds it: the chat still runs in `from`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingHandover>,
    /// With `pending`: how much of the chat the new agent would get now.
    /// Absent when the chat could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub earlier: Option<EarlierCount>,
}

/// The entry `harness` describes for itself. Only its own namespace can take
/// a chat, so another namespace's description of the id is never a target.
fn own_entry(harness: &str, described: &[(String, Value)]) -> Option<HarnessEntry> {
    find_described(harness, described.iter().cloned())
        .filter(|(function_id, _)| namespace_of(function_id) == harness)
        .map(|(_, entry)| entry)
}

pub(super) fn target_error(
    code: &str,
    message: String,
    session_id: &str,
    to: &str,
) -> HarnessError {
    HarnessError::rejected(code, message, json!({ "session_id": session_id, "to": to }))
}

/// The chat, the harness it runs in and the one it goes to.
pub(super) type Ids<'a> = (&'a str, &'a str, &'a str);

/// `more` names what `reason` alone does not say, one key and its value.
pub(super) fn refused(
    reason: &str,
    message: String,
    more: Option<(&str, Value)>,
    (session_id, from, to): Ids<'_>,
) -> HarnessError {
    let mut extra = json!({ "reason": reason, "session_id": session_id, "from": from, "to": to });
    if let Some((key, value)) = more {
        extra[key] = value;
    }
    HarnessError::rejected("switch_refused", message, extra)
}

/// A chat no switch moves; `why` says what it is.
pub(super) fn not_switchable(why: &str, message: String, ids: Ids<'_>) -> HarnessError {
    refused("not_switchable", message, Some(("why", json!(why))), ids)
}

/// The chat may ask less with the new agent, and the person has not said yes
/// to `question`. `tail` is what else they have to know.
pub(super) fn needs_yes(question: &NeedsYes, tail: &str, ids: Ids<'_>) -> HarnessError {
    let message = format!("{} {tail}", question.sentence);
    let more = Some(("needs_yes", json!(question)));
    refused("needs_yes", message.trim_end().into(), more, ids)
}

/// The approval gate is there and did not say the chat's permission mode.
fn mode_unread(detail: &str, to_name: &str, ids: Ids<'_>) -> HarnessError {
    tracing::warn!(session_id = ids.0, %detail, "harness switch: the chat's permission mode was not read");
    let message = format!(
        "The approval gate did not say which permission mode this chat has, so nobody knows what {to_name} has to ask you. Try again in a moment."
    );
    refused("mode_unread", message, None, ids)
}

/// Whether the call failed because nobody registers the function any more.
/// Only the outer code counts: a worker quotes the errors of its own calls.
pub(crate) fn is_gone(error: &str) -> bool {
    error.starts_with("remote error (function_not_found)")
}

/// What the registry says of the old agent's worker.
enum OldWorker {
    /// It lets go of a chat when asked.
    Asked,
    /// It runs and holds nothing: its harness registers no release, or the
    /// agent was removed from its settings.
    Left,
    /// Nothing of it is registered.
    Gone,
}

/// `worker` is the one that ran the chat's last turn; without one, a harness
/// nobody registers counts as gone.
fn old_worker(snapshot: &FunctionsSnapshot, from: &str, worker: Option<&str>) -> OldWorker {
    let runs = |worker: &str| {
        let own = format!("{worker}::");
        let mut callable = snapshot.functions.iter().map(|f| &f.function_id);
        snapshot.internal_ids.iter().any(|id| id.starts_with(&own))
            || callable.any(|id| id.starts_with(&own))
    };
    if registered(snapshot, &format!("{from}{RELEASE_SUFFIX}")) {
        OldWorker::Asked
    } else if turn_registered(snapshot, from) || worker.is_some_and(runs) {
        OldWorker::Left
    } else {
        OldWorker::Gone
    }
}

enum Released {
    Released {
        /// Whether the agent asked for more than the chat's permission mode
        /// says; an older worker does not say.
        asks: Option<bool>,
    },
    Busy(Busy),
}

/// Why an agent's worker keeps a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Busy {
    pub reason: String,
    /// What still runs, by name; not every worker says it.
    pub what: Option<String>,
}

/// Ask the old harness's worker to give up the chat; `Err` says why it did not.
async fn call_release(
    deps: &Deps,
    function_id: &str,
    session_id: &str,
) -> Result<Released, String> {
    let call = deps.iii.call(CallRequest {
        function_id: function_id.to_string(),
        payload: json!({"session_id": session_id, "moves": true}),
        action: None,
        timeout_ms: Some(RELEASE_TIMEOUT_MS),
    });
    match tokio::time::timeout(Duration::from_millis(RELEASE_TIMEOUT_MS), call).await {
        Err(_) => Err(format!(
            "it did not answer within {} s",
            RELEASE_TIMEOUT_MS / 1000
        )),
        Ok(Err(error)) => Err(error.to_string()),
        Ok(Ok(answer)) if answer["status"] == "released" => Ok(Released::Released {
            asks: answer["asks"].as_bool(),
        }),
        Ok(Ok(answer)) if answer["status"] == "busy" => Ok(Released::Busy(Busy {
            reason: answer["reason"].as_str().unwrap_or("turn").to_string(),
            what: answer["what"]
                .as_str()
                .map(|what| crate::description::one_line(what, WHAT_MAX))
                .filter(|what| !what.is_empty()),
        })),
        Ok(Ok(answer)) => Err(format!("it answered {answer}")),
    }
}

/// Why an agent's worker keeps a chat, and what the person can do before they
/// `then` do what they wanted.
fn busy_words(agent: &str, busy: &Busy, then: &str) -> String {
    match busy.reason.as_str() {
        "subagent" => format!(
            "{agent} still has a sub-agent working in the background. Wait for it to finish or stop it, then {then}."
        ),
        "background" => {
            let what = busy.what.as_ref();
            let what = what.map(|what| format!(": {what}")).unwrap_or_default();
            format!(
                "{agent} still runs a command in the background{what}. Wait for it to finish or stop it, then {then}."
            )
        }
        "card" => format!("{agent} waits for your answer. Answer or dismiss it, then {then}."),
        "message" => format!(
            "A message for {agent} still waits in this chat. Let it through or remove it, then {then}."
        ),
        _ => format!("{agent} is still finishing its last turn. Try again in a moment."),
    }
}

/// Whether any sub-agent below `session_id`, at any depth, is working. A
/// read-only child is its agent's own and does not count, but its children
/// are still walked.
async fn working_descendant(
    session: &SessionClient,
    session_id: &str,
) -> Result<bool, HarnessError> {
    let mut seen = BTreeSet::from([session_id.to_string()]);
    let mut queue = VecDeque::from([session_id.to_string()]);
    while let Some(parent) = queue.pop_front() {
        for link in session.children(&parent).await? {
            if !link.read_only && link.status.as_deref() == Some("working") {
                return Ok(true);
            }
            if seen.insert(link.session_id.clone()) {
                queue.push_back(link.session_id);
            }
        }
    }
    Ok(false)
}

/// `text` as the start of a sentence.
fn capitalized(text: &str) -> String {
    let (first, rest) = text.split_at(text.chars().next().map_or(0, char::len_utf8));
    first.to_uppercase() + rest
}

/// `harness::switch` as it is called from outside: the yes in it is the
/// person's to give, so nobody else's counts.
pub async fn handle_call(deps: &Deps, req: SwitchRequest) -> Result<SwitchResponse, HarnessError> {
    let by_person = calling_chat::is_a_persons_app(iii_sdk::current_invocation().as_ref());
    if req.confirmed.is_some() && !by_person {
        return Err(target_error(
            "yes_not_from_person",
            "Only the person can say yes to this, in one of iii's apps or in the browser. Nothing changed.".into(),
            &req.session_id,
            &req.harness,
        ));
    }
    handle(deps, req).await
}

pub async fn handle(deps: &Deps, req: SwitchRequest) -> Result<SwitchResponse, HarnessError> {
    if req.when.is_some() {
        return Box::pin(pending_handover::pick(deps, req)).await;
    }
    let id = req.session_id.as_str();
    let _picks = deps.picks.guard(id).await;
    // The target is checked before the lock: describe calls can be slow.
    let target = target(deps, id, &req.harness, None).await?;
    let _guard = deps.locks.guard(id).await;
    let stored = chat(deps, id).await?;
    let ready = check(deps, id, stored, &target, None, req.anyway).await?;
    let says_yes = Yes {
        anyway: req.anyway,
        confirmed: req.confirmed.as_deref(),
    };
    let from = hand_over(deps, id, &target, ready, says_yes, Map::new()).await?;
    Ok(SwitchResponse {
        session_id: req.session_id,
        from,
        to: req.harness,
        pending: None,
        earlier: None,
    })
}

/// A harness that can take a chat over, and the registry it was found in.
pub(super) struct Target {
    pub entry: HarnessEntry,
    snapshot: Arc<FunctionsSnapshot>,
    described: Vec<(String, Value)>,
}

/// The harness `to`, when a started chat (`id`) can go there. `name` is what a
/// person knows it by, in case nobody describes it any more.
pub(super) async fn target(
    deps: &Deps,
    id: &str,
    to: &str,
    name: Option<&str>,
) -> Result<Target, HarnessError> {
    let (snapshot, described) = describe_all(deps).await;
    // This worker's own loop: it runs, and nothing has to be signed in.
    if to == III {
        return Ok(Target {
            entry: iii_entry(),
            snapshot,
            described,
        });
    }
    let Some(target) = own_entry(to, &described) else {
        return Err(target_error(
            "target_unavailable",
            format!(
                "No harness called \"{}\" is on this engine. Settings › Harnesses lists the ones you can use.",
                name.unwrap_or(to)
            ),
            id,
            to,
        ));
    };
    let to_name = target.name.as_str();
    if !turn_registered(&snapshot, to) {
        return Err(target_error(
            "target_unavailable",
            format!(
                "{to_name} is not available: the {} worker is not running. Start it, then switch again.",
                target.worker
            ),
            id,
            to,
        ));
    }
    if target.state != HarnessState::Ready {
        return Err(target_error(
            "target_unavailable",
            format!(
                "{to_name} is not ready. {}",
                target
                    .detail
                    .as_deref()
                    .unwrap_or("Set it up in Settings › Harnesses, then switch again.")
            ),
            id,
            to,
        ));
    }
    if !target.capabilities.switch_to {
        return Err(target_error(
            "target_cannot_switch",
            format!(
                "{to_name} can't take over a chat that already started. Start a new chat in {to_name} instead."
            ),
            id,
            to,
        ));
    }

    Ok(Target {
        entry: target,
        snapshot,
        described,
    })
}

/// The chat as it is stored.
pub(super) async fn chat(deps: &Deps, id: &str) -> Result<StoredSession, HarnessError> {
    super::delete_session_tree::ensure_live(deps, id).await?;
    let stored = deps.session().await.stored(id).await?;
    stored.ok_or_else(|| HarnessError::InvalidRequest(format!("session `{id}` does not exist")))
}

/// A chat that nothing holds back: what [`check`] read of it, and the claims
/// that keep iii from starting anything in it until the move is over.
pub(super) struct Ready {
    from: String,
    from_name: String,
    stored: StoredSession,
    last_turn: Option<Box<ExtTurnRecord>>,
    last_iii_turn: Option<Box<TurnRecord>>,
    old_worker: OldWorker,
    /// What the move changes about what the chat asks.
    pub(super) rights: Option<Rights>,
    _compaction: Option<Running>,
    _activity: LockGuard,
}

/// Everything that holds a chat back, looked at without a change to anything.
/// The caller holds the chat's lock, as for [`hand_over`].
/// `folder` is the one the next turn runs in, when it is not the chat's own.
pub(super) async fn check(
    deps: &Deps,
    id: &str,
    stored: StoredSession,
    target: &Target,
    folder: Option<&str>,
    anyway: bool,
) -> Result<Ready, HarnessError> {
    let Target {
        entry,
        snapshot,
        described,
    } = target;
    let (to, to_name) = (entry.id.as_str(), entry.name.as_str());
    let session = deps.session().await;
    let raw = stored.harness.as_deref().filter(|h| !h.is_empty());
    let from = session_harness(raw, Some(&stored.metadata));
    let iii = from == III;
    let source = if iii {
        Some(iii_entry())
    } else {
        own_entry(&from, described)
    };
    let last_turn = super::ext_turn::get_record(deps, id).await?.map(Box::new);
    // An agent nobody describes any more still has the name its last turn ran
    // under, or before its first turn here the one the chat was handed to.
    let handed_to;
    let from_name = match (&source, &last_turn) {
        (Some(source), _) => source.name.as_str(),
        (None, Some(turn)) if turn.harness == from => turn.name.as_str(),
        _ => {
            handed_to = handover::name_of(deps, id, &from).await;
            handed_to.as_deref().unwrap_or(&from)
        }
    }
    .to_string();
    let ids = (id, from.as_str(), to);
    let refuse = |reason: &str, message: String| refused(reason, message, None, ids);
    let not_switchable = |why: &str, message: String| not_switchable(why, message, ids);

    if raw == Some(to) || (iii && to == III) {
        return Err(refuse(
            "same_harness",
            format!("This chat already runs in {to_name}."),
        ));
    }
    if raw.is_none() && !iii {
        return Err(not_switchable(
            "old_version",
            format!(
                "This chat was started by an older version of {from_name}, so its harness can't change. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if super::send::is_read_only(&stored.metadata) {
        return Err(not_switchable(
            "read_only",
            format!(
                "This chat is read-only, so its harness can't change. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if stored
        .metadata
        .get("archived_at")
        .is_some_and(|at| !at.is_null())
    {
        return Err(not_switchable(
            "archived",
            "This chat is archived, so its harness can't change. Take it out of the archive, then switch.".into(),
        ));
    }
    if stored
        .metadata
        .get("parent_session_id")
        .is_some_and(Value::is_string)
    {
        return Err(not_switchable(
            "sub_agent",
            "This chat belongs to a sub-agent, so its harness can't change. Switch the chat that started it instead.".into(),
        ));
    }
    if source.as_ref().is_some_and(|e| !e.capabilities.switch_from) {
        return Err(refuse(
            "source_cannot_switch",
            format!(
                "{from_name} can't hand a chat over to another harness. Start a new chat in {to_name} instead."
            ),
        ));
    }
    if last_turn
        .as_ref()
        .is_some_and(|record| record.limits.is_some())
    {
        return Err(not_switchable(
            "limited",
            format!(
                "What this chat may do was set where it started, so its harness can't change here. Start a new chat in {to_name} instead."
            ),
        ));
    }
    // Before the running turn: an agent that asked is held up by the person,
    // and "still working" would have them wait for it.
    if let Some(card) = crate::ask_store::open_cards(deps, id).await?.first() {
        let (kind, message) = if card.asks_permission() {
            (
                "permission",
                format!(
                    "{from_name} is waiting for your permission on a card in this chat. Allow or decline it, then switch."
                ),
            )
        } else {
            (
                "question",
                format!(
                    "{from_name} asked you a question in this chat that is still open. Answer or dismiss it, then switch."
                ),
            )
        };
        return Err(refused(
            "open_card",
            message,
            Some(("card", json!(kind))),
            ids,
        ));
    }
    // The claim is held to the end: no compaction of iii's starts in between.
    let (last_iii_turn, claim) = if iii {
        let (turn, claim) = switch_iii::last_turn(deps, &stored.metadata, to_name, ids).await?;
        (turn.map(Box::new), Some(claim))
    } else {
        (None, None)
    };
    let running = last_turn
        .as_ref()
        .is_some_and(|record| record.status == TurnStatus::Running);
    if running || session.status(id).await?.as_deref() == Some("working") {
        return Err(refuse(
            "turn_running",
            format!(
                "{from_name} is still working on this chat. Wait for the turn to end or stop it, then switch."
            ),
        ));
    }
    let timeout = deps.cfg().await.session_timeout_ms;
    if !crate::state::list_queued(&deps.iii, id, timeout)
        .await?
        .is_empty()
    {
        return Err(refuse(
            "queued_messages",
            format!(
                "This chat has queued messages for {from_name}. Remove them or let them run, then switch."
            ),
        ));
    }
    let now = AgentMessage::now_ms();
    // A spent observer still stored may be claimed and waiting on this lock to
    // deliver. So may an expired one: its fire was claimed before the
    // deadline, and the delivery marks it in flight until it is retired.
    let (reports, mut observers): (Vec<_>, Vec<_>) = deps
        .bindings()
        .await
        .list_for_owner(id)
        .await?
        .into_iter()
        .filter(|b| {
            b.observer_id.is_some()
                && (deps.deliveries.contains(&b.id)
                    || !matches!(b.lifecycle.expires_at, Some(at) if now >= at))
        })
        .partition(|b| crate::child_report::mode(b).is_some());
    // The harness's own observer of a sub-agent carries its result here:
    // removing it, as the next refusal says to, would lose the result.
    if let Some(report) = reports.first() {
        let name = report
            .source
            .as_ref()
            .and_then(|source| source.args.as_ref()?["name"].as_str())
            .filter(|name| !name.trim().is_empty());
        let who = match name {
            Some(name) => format!("{name}, a sub-agent of this chat,"),
            None => "A sub-agent of this chat".into(),
        };
        return Err(refuse(
            "subagent_working",
            format!(
                "{who} has not reported back yet, and its result comes to this chat. Wait for it or stop it, then switch."
            ),
        ));
    }
    if !observers.is_empty() {
        observers.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let mut labels = observers
            .iter()
            .take(3)
            .map(|b| {
                super::observers_list::binding_label(b)
                    .or(b.source.as_ref().map(|s| s.function_id.as_str()))
                    .unwrap_or(&b.id)
            })
            .collect::<Vec<_>>()
            .join(", ");
        if observers.len() > 3 {
            labels.push_str(&format!(" and {} more", observers.len() - 3));
        }
        return Err(refuse(
            "observing",
            format!(
                "This chat has observers that would notify it: {labels}. Remove them in the chat's observers panel, then switch."
            ),
        ));
    }
    if working_descendant(&session, id).await? {
        return Err(refuse(
            "subagent_working",
            "A sub-agent of this chat is still working. Wait for it to finish or stop it, then switch.".into(),
        ));
    }

    if !registered(snapshot, SET_HARNESS_FN) {
        return Err(HarnessError::Dependency(
            "session-manager does not register session::set-harness; update it to switch a chat's harness".into(),
        ));
    }
    // A step of iii's loop holds it to its very end, past the turn's last
    // record. Kept until the chat has moved, so no step writes in between.
    let Some(activity) = deps.turn_activity.try_guard(id) else {
        return Err(refuse(
            "agent_busy",
            format!("{from_name} is still finishing its last turn. Try again in a moment."),
        ));
    };
    // Else the old agent is let go, and the new one's first turn fails.
    let own_folder = || {
        let scope = stored.metadata.get(FS_SCOPE_KEY)?;
        scope.get(FS_SCOPE_ROOT_KEY)?.as_str()
    };
    if let Some(folder) = folder.or_else(own_folder)
        && is_folder_gone(deps, folder).await
    {
        return Err(refused(
            "folder_gone",
            format!(
                "The folder {folder} is gone, so {to_name} can't work in it. The chat is still in {from_name}. Bring the folder back or pick another one, then try again."
            ),
            Some(("folder", json!(folder))),
            ids,
        ));
    }
    // Asked before anything is let go: a chat whose approvals cannot end stays.
    if let Err(standing) = standing_approvals::check(deps, id).await {
        let (reason, message) = match standing {
            Standing::GateTooOld => (
                "approvals_outdated_gate",
                format!(
                    "What you always allowed in this chat was allowed to {from_name} and ends when the chat goes to {to_name}, but this engine's approval-gate worker is too old to end it. Update approval-gate, or remove these approvals by hand, then switch."
                ),
            ),
            Standing::GateStopped => (
                "approvals_unread",
                format!(
                    "The approval-gate worker isn't running, so what you always allowed in this chat can't end, as it does when the chat goes to {to_name}. Start approval-gate, then switch."
                ),
            ),
            Standing::Unread(detail) => {
                tracing::warn!(session_id = id, %detail, "harness switch: the chat's standing approvals were not read");
                (
                    "approvals_unread",
                    format!(
                        "The approval gate did not say what you always allowed in this chat, which ends when the chat goes to {to_name}. Try again in a moment."
                    ),
                )
            }
        };
        return Err(refuse(reason, message));
    }
    let worker = last_turn.as_ref().map(|turn| turn.worker.as_str());
    let old_worker = if iii {
        // This one: the chat's turn was looked at above.
        OldWorker::Left
    } else {
        old_worker(snapshot, &from, worker)
    };
    if matches!(old_worker, OldWorker::Gone) && !anyway {
        return Err(worker_gone(&from_name, ids));
    }
    let rights = if iii || handover::between_acp_agents(&from, to) {
        let read = Rights::read(deps, id, (&from, &from_name), entry, snapshot).await;
        let rights = read.map_err(|detail| mode_unread(&detail, to_name, ids))?;
        if rights.is_stuck() {
            return Err(refuse(
                "mode_unread",
                format!(
                    "{from_name} asked you first in this chat, so the chat goes to Manual when it goes to {to_name}, but the approval-gate worker isn't running. Start approval-gate, then switch."
                ),
            ));
        }
        Some(rights)
    } else {
        None
    };
    Ok(Ready {
        rights,
        from,
        from_name,
        stored,
        last_turn,
        last_iii_turn,
        old_worker,
        _compaction: claim,
        _activity: activity,
    })
}

fn worker_gone(from_name: &str, ids: Ids<'_>) -> HarnessError {
    let message = format!(
        "{from_name} can't let go of this chat: its worker is not running. The chat is still in {from_name}. Start it and try again, or hand the chat over anyway: what {from_name} remembers of it is then lost."
    );
    let more = Some(("worker_gone", json!(true)));
    refused("release_failed", message, more, ids)
}

/// Whether the worker that serves the files says that `folder` is not there.
/// It answers the same (`S211`) for one it protects, so one this process sees is
/// there; what it can't see may be on another machine, where the worker's word
/// counts. Without an answer nobody knows, and the new agent's turn finds out.
async fn is_folder_gone(deps: &Deps, folder: &str) -> bool {
    if deps.function_known_absent(STAT_FN).await {
        return false;
    }
    let call = deps.iii.call(CallRequest {
        function_id: STAT_FN.into(),
        payload: json!({ "path": folder }),
        action: None,
        timeout_ms: Some(deps.cfg().await.session_timeout_ms),
    });
    match call.await {
        Ok(entry) => entry["is_dir"] == false,
        Err(iii_sdk::errors::Error::Remote { code, .. }) => {
            code == "S211" && !tokio::fs::try_exists(folder).await.unwrap_or(false)
        }
        Err(_) => false,
    }
}

/// What the person said yes to.
#[derive(Debug, Clone, Copy)]
pub(super) struct Yes<'a> {
    /// The chat leaves although its old agent's worker is gone.
    pub anyway: bool,
    /// The new agent may ask less than the chat did: the id of the question.
    pub confirmed: Option<&'a str>,
}

/// Move a chat that [`check`] found ready, and store what was `picked` for the
/// new harness with it. The harness it came from.
pub(super) async fn hand_over(
    deps: &Deps,
    id: &str,
    target: &Target,
    ready: Ready,
    Yes { anyway, confirmed }: Yes<'_>,
    mut picked: Map<String, Value>,
) -> Result<String, HarnessError> {
    let (to, to_name) = (target.entry.id.as_str(), target.entry.name.as_str());
    let (from, from_name) = (ready.from.as_str(), ready.from_name.as_str());
    let ids = (id, from, to);
    let refuse = |reason: &str, message: String| refused(reason, message, None, ids);
    let mut rights = ready.rights;
    if let Some(rights) = &mut rights {
        rights.recall(confirmed);
    }
    if let Some(question) = rights.as_ref().and_then(|r| r.unanswered(confirmed)) {
        return Err(needs_yes(&question, "", ids));
    }
    let last_turn = ready.last_turn.as_deref();
    let last_iii_turn = ready.last_iii_turn.as_deref();
    let metadata = &ready.stored.metadata;
    let session = deps.session().await;
    let mut old_agent = handover::old_agent(deps, from_name, last_turn, metadata);
    if from == III {
        old_agent = switch_iii::old_agent(deps, old_agent, last_iii_turn).await;
    }
    let mut planned = handover::planned(from, to, old_agent, to_name);
    if from == III {
        planned.left_behind = switch_iii::left_behind(deps, id, last_iii_turn).await;
    }
    if to == III {
        planned.not_brought_back = switch_iii::not_brought_back(metadata);
    }
    // The last look before anything is written: the person may have made the
    // chat stricter since.
    if from == III
        && let Some(rights) = &mut rights
    {
        let stricter = rights.is_stricter_now(deps).await;
        if stricter.map_err(|detail| mode_unread(&detail, to_name, ids))?
            && let Some(question) = rights.unanswered(confirmed)
        {
            pending_handover::ask_again(deps, id, &ready.stored, rights).await;
            return Err(needs_yes(&question, "", ids));
        }
    }
    switch_iii::settle_side_chats(deps, last_iii_turn, ids).await?;
    let release = format!("{from}{RELEASE_SUFFIX}");
    let releases = match ready.old_worker {
        OldWorker::Asked => match call_release(deps, &release, id).await {
            Ok(Released::Released { asks }) => {
                if let Some(rights) = &mut rights {
                    rights.released(asks);
                }
                true
            }
            Ok(Released::Busy(busy)) => {
                return Err(refuse("agent_busy", busy_words(from_name, &busy, "switch")));
            }
            Err(detail) if is_gone(&detail) => {
                if !anyway {
                    return Err(worker_gone(from_name, ids));
                }
                false
            }
            Err(detail) => {
                let why = format!("{from_name} did not let go of this chat ({detail}).");
                handover::not_moved(deps, id, planned, &why, true).await;
                return Err(refuse(
                    "release_failed",
                    format!(
                        "{why} It may already have ended its agent session for this chat; the chat is still in {from_name}. Try the switch again."
                    ),
                ));
            }
        },
        OldWorker::Left | OldWorker::Gone => false,
    };
    // From here a failure leaves the chat on the old harness: say so to the
    // person.
    let tail = if releases {
        format!(
            "{from_name} already ended its agent session for this chat. The chat is still in {from_name}, and its next message starts a new agent session there with the earlier messages as text. Try the switch again."
        )
    } else {
        format!("The chat is still in {from_name}. Try the switch again.")
    };
    // Left when its removal failed as the chat went the other way: with it, that
    // turn would decide what the chat runs on in iii.
    if to == III
        && let Err(error) = switch_iii::forget_leftover(deps, id).await
    {
        tracing::warn!(session_id = id, %error, "harness switch: iii's earlier turn record not cleared");
        let why = "the harness could not clear its record of the chat's earlier turn in iii";
        handover::not_moved(deps, id, planned, &capitalized(why), true).await;
        return Err(HarnessError::State(format!(
            "The switch to {to_name} did not finish: {why}. {tail}"
        )));
    }
    if let Some(rights) = &mut rights {
        // The agent asked for more than its worker said before, and the new one
        // would not.
        if let Some(question) = rights.unanswered(confirmed) {
            pending_handover::ask_again(deps, id, &ready.stored, rights).await;
            handover::not_moved(deps, id, planned, &question.sentence, true).await;
            return Err(needs_yes(&question, &tail, ids));
        }
        // Before anything else changes: a chat that can't be set to Manual stays
        // with the agent that asked.
        if rights.sets_manual() {
            let change = rights.change();
            if let Err(detail) = rights.set_manual(deps).await {
                let why = format!(
                    "{from_name} asked for more than this chat's permission mode, and the chat could not be set to Manual ({detail})"
                );
                handover::not_moved(deps, id, planned, &why, true).await;
                return Err(HarnessError::Dependency(format!(
                    "The switch to {to_name} did not finish: {why}. {tail}"
                )));
            }
            planned.permissions = change;
        }
    }
    super::ext_turn::note_taken(deps, last_turn).await;
    // The old harness's key ends here; none is taken until the chat has moved.
    let cleared = async {
        let key = crate::chat_key::end(deps, id).await?;
        super::ext_turn::forget(deps, id).await.map(|()| key)
    };
    let _key = match cleared.await {
        Ok(key) => key,
        Err(error) => {
            tracing::warn!(session_id = id, %error, "harness switch: turn record not cleared");
            let why = "the harness could not clear its record of the chat's last turn";
            handover::not_moved(deps, id, planned, &capitalized(why), true).await;
            return Err(HarnessError::State(format!(
                "The switch to {to_name} did not finish: {why}. {tail}"
            )));
        }
    };
    // Stored before the chat moves, so its line can still be written later.
    let acp = handover::between_acp_agents(from, to);
    let follows = acp && target.entry.follows_chat_mode;
    if let Err(error) = handover::open(deps, id, planned.clone(), follows).await {
        tracing::warn!(session_id = id, %error, "harness switch: the move was not stored");
        let why = "the harness could not store the move";
        handover::not_moved(deps, id, planned, &capitalized(why), true).await;
        return Err(HarnessError::State(format!(
            "The switch to {to_name} did not finish: {why}. {tail}"
        )));
    }
    // Before the chat moves: a failure leaves it with the agent they were
    // given to.
    let ended = standing_approvals::end(deps, id).await;
    if let Some(detail) = ended.failed {
        handover::undo(deps, id).await;
        let why = if ended.any {
            format!("only a part of what you always allowed in this chat has ended ({detail})")
        } else {
            format!("what you always allowed in this chat could not be ended ({detail})")
        };
        handover::not_moved(deps, id, planned, &capitalized(&why), true).await;
        return Err(HarnessError::Dependency(format!(
            "The switch to {to_name} did not finish: {why}. {tail}"
        )));
    }
    planned.approvals_ended = ended.any;
    if ended.any {
        handover::approvals_ended(deps, id).await;
    }
    if acp && let Some(rights) = &mut rights {
        // The last look: the person may have made the chat stricter since.
        match rights.is_stricter_now(deps).await {
            Ok(false) => {}
            Ok(true) => {
                if let Some(question) = rights.unanswered(confirmed) {
                    handover::undo(deps, id).await;
                    pending_handover::ask_again(deps, id, &ready.stored, rights).await;
                    handover::not_moved(deps, id, planned, &question.sentence, true).await;
                    return Err(needs_yes(&question, &tail, ids));
                }
            }
            Err(detail) => {
                tracing::warn!(session_id = id, %detail, "harness switch: the chat's permission mode was not read again");
                handover::undo(deps, id).await;
                let why =
                    "The approval gate did not say again which permission mode this chat has.";
                handover::not_moved(deps, id, planned, why, true).await;
                return Err(refuse("mode_unread", format!("{why} {tail}")));
            }
        }
    }
    // Keep the previous settings with the move, including in a copy of the chat.
    let mut past = metadata
        .get(handover::PAST_KEY)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    past.push(
        json!({"harness": from, "name": from_name, "until": AgentMessage::now_ms(), "to": to}),
    );
    let mut past = Value::Array(past);
    if from == III {
        switch_iii::remember(&mut past, metadata, last_iii_turn);
    }
    picked.insert(handover::PAST_KEY.into(), past);
    let mut cleared = CLEARED_META_KEYS.to_vec();
    if to == III {
        cleared.extend(switch_iii::CHOSEN_HERE);
        if !picked.contains_key("model") {
            for (key, value) in switch_iii::last_choice(deps, metadata).await {
                picked.entry(key).or_insert(value);
            }
        }
    }
    // What was said is in the transcript, which the next harness is given.
    crate::said::told(deps, id).await;
    // One write moves the chat, ends the pick and stores what was picked: a
    // stop before it leaves the chat and the pick as they were, and a stop
    // after it leaves the chat with its new agent.
    let moved = session.set_harness(id, to, &cleared, picked);
    if let Err(error) = moved.await {
        // The answer may be all that was lost. Without this one either, nobody
        // can say where the chat is.
        let moved = match session.stored(id).await {
            Ok(Some(now)) => Some(now.harness.as_deref() == Some(to)),
            _ => None,
        };
        if moved != Some(true) {
            tracing::warn!(session_id = id, %error, "harness switch: new harness not saved");
            let known = moved.is_some();
            // Else it stays stored: if the chat did move, its line comes with
            // the next turn there.
            if known {
                handover::undo(deps, id).await;
            }
            let detail = match &error {
                HarnessError::Dependency(text) => text.clone(),
                other => other.to_string(),
            };
            let why = format!("the new harness could not be saved ({detail})");
            handover::not_moved(deps, id, planned, &capitalized(&why), known).await;
            let stands = if known {
                tail
            } else {
                format!(
                    "It is not known whether the chat is in {from_name} or {to_name} now: its next message shows it."
                )
            };
            return Err(HarnessError::Dependency(format!(
                "The switch to {to_name} did not finish: {why}. {stands}"
            )));
        }
    }
    if let Err(error) = pending_handover::forget(deps, id).await {
        tracing::warn!(session_id = id, %error, "harness switch: the pick was not removed");
    }
    switch_iii::forget(deps, id, last_iii_turn).await;
    handover::moved(deps, id, ended.any).await;
    Ok(ready.from)
}

#[cfg(test)]
#[path = "switch_tests.rs"]
pub(crate) mod tests;
