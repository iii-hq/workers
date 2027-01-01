//! What a chat says about its move to another harness (`harness::switch`).
//!
//! Each move is one transcript entry, a `role: "custom"` message of type
//! [`SWITCH_ENTRY`] whose `details` are [`Details`] and whose text is a plain
//! sentence for a client that knows nothing of them. It says "handing over"
//! from the move on, and "done" only once the new agent has read the earlier
//! part of the chat. A message, not a custom entry: only a message can be
//! changed after it was written.
//!
//! What is still to be settled or written is one row per chat in [`SCOPE`],
//! stored before the chat moves, so a line that could not be written comes
//! with the next turn. The row goes once the line says how the move ended, and
//! the new agent's worker keeps that the chat's permission mode decides there
//! ([`owes_mode`]).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::ask_store::RelayCaller;
use crate::clients::session::LoadedEntry;
use crate::deps::Deps;
use crate::error::HarnessError;
use crate::functions::ext_turn::{EarlierPart, ExtTurnRecord, RanModel};
use crate::functions::harnesses::{III, TURN_SUFFIX};
use crate::handoff::{Handoff, SWITCH_ENTRY, SWITCH_FAILED_ENTRY};
use crate::types::content::ContentBlock;
use crate::types::message::{AgentMessage, CustomMessage, CustomRoleTag};
use crate::types::turn::{TurnRecord, TurnStatus};

pub const SCOPE: &str = "harness_handover";

pub(crate) fn between_acp_agents(from: &str, to: &str) -> bool {
    from.starts_with("acp-") && to.starts_with("acp-")
}

/// The most characters of a failure's reason the line shows.
const REASON_CHARS: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum State {
    HandingOver,
    Done,
    Failed,
}

/// One side of the move, as a person knows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Agent {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<RanModel>,
    /// The account's name, where the agent has several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The profile iii's own agent ran as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// What was chosen for a chat in iii before it went to another agent, and is not
/// in force there now that it is back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct NotBack {
    /// `profile`, `instructions`, `skills`.
    pub kinds: Vec<String>,
    /// The profile's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

/// How much of the chat the new agent was given.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Earlier {
    pub messages: usize,
    pub calls: usize,
    /// Items left out for size.
    pub left_out: usize,
    /// `harness::handoff::render` answers the text itself for this entry.
    pub before_entry_id: String,
}

/// The `details` of the entry. An entry of before has only `from` and `to`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Details {
    /// The entry's text again, for a reader that sees only the details.
    pub message: String,
    pub from: String,
    pub to: String,
    pub state: State,
    /// The harness that has the chat; absent when that is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
    pub old_agent: Agent,
    pub new_agent: Agent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier: Option<Earlier>,
    /// What the old agent had and the new one does not take over: `profile`,
    /// `instructions`, `skills`, `hooks`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_behind: Vec<String>,
    /// Of a chat that comes back to iii.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_brought_back: Option<NotBack>,
    /// The person had allowed something for good in the chat, and it ended.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approvals_ended: bool,
    /// The chat went to another permission mode with the move, in a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permissions: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Row {
    entry_id: String,
    details: Details,
    /// The move before this one, while its line does not say yet how it ended.
    /// It counts again when the chat never made this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    older: Option<Box<Row>>,
    /// The entry is in the transcript.
    #[serde(default)]
    written: bool,
    /// The entry says what `details` say.
    #[serde(default)]
    shown: bool,
    #[serde(default)]
    next: Next,
    /// The new agent asked for the earlier part in the turn that runs.
    #[serde(default)]
    asked: bool,
    /// The turn that runs was started with a command, which carries nothing.
    #[serde(default)]
    command: bool,
    /// The new agent hears the chat's mode until a turn completes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    owes_mode: Vec<String>,
}

/// Whether the earlier part of the chat still comes to the new agent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Next {
    /// With the next message.
    #[default]
    Again,
    /// The agent was given it, its turn failed, and its worker does not say
    /// whether it was read.
    Unknown,
    /// No: it was read, or it never will be. Nothing changes any more, and the
    /// row goes once it is shown.
    Never,
}

impl Row {
    /// The move that brought the chat to `harness`, where it is: this one, or
    /// an older one when this one was stored and never made.
    fn that_led_to(self, harness: &str) -> Option<Row> {
        let mut row = self;
        while row.details.to != harness {
            row = *row.older?;
        }
        Some(row)
    }
    /// It brought the chat to `harness`, and its line doesn't say yet how it ended.
    fn is_open_to(&self, harness: &str) -> bool {
        self.next != Next::Never && self.details.to == harness
    }
    /// The new agent got what comes before `before_entry_id`.
    fn give(&mut self, before_entry_id: &str, given: Option<&Handoff>) {
        self.asked = true;
        self.details.earlier = Some(Earlier {
            messages: given.map_or(0, |g| g.messages),
            calls: given.map_or(0, |g| g.calls),
            left_out: given
                .and_then(|g| g.omitted.as_ref())
                .map_or(0, |omitted| omitted.count),
            before_entry_id: before_entry_id.into(),
        });
    }
}

/// A move of a chat from one harness to another, before it began.
pub(crate) fn planned(from: &str, to: &str, old_agent: Agent, new_name: &str) -> Details {
    Details {
        message: String::new(),
        from: from.into(),
        to: to.into(),
        state: State::HandingOver,
        now: Some(to.into()),
        old_agent,
        new_agent: Agent {
            name: new_name.into(),
            ..Agent::default()
        },
        reason: None,
        earlier: None,
        left_behind: Vec::new(),
        not_brought_back: None,
        approvals_ended: false,
        permissions: None,
    }
}

/// Per-move settings for chats that return to an earlier harness.
pub(crate) const PAST_KEY: &str = "earlier_harnesses";

/// The last move recorded in the chat's metadata.
pub(crate) fn came_to(metadata: &Map<String, Value>, harness: &str) -> bool {
    metadata
        .get(PAST_KEY)
        .and_then(Value::as_array)
        .and_then(|past| past.last())
        .is_some_and(|last| last["to"] == harness)
}

/// What a turn has to say of the chat's permission mode ([`owes_mode`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwesMode {
    /// Nothing: the chat was not handed over, or the agent does not go by it.
    No,
    /// That it decides, since the move at this time (epoch milliseconds).
    Since(i64),
    /// It decides, and the worker of Claude Code does not say that it goes by it.
    NotFollowed,
    /// It decides, and that worker did not answer whether it goes by it.
    NoAnswer,
}

/// The old agent as the chat's last turn ran it.
pub(crate) fn old_agent(
    deps: &Deps,
    name: &str,
    last: Option<&ExtTurnRecord>,
    metadata: &Map<String, Value>,
) -> Agent {
    let picked = || {
        let id = metadata
            .get("model")?
            .as_str()
            .filter(|id| !id.is_empty())?;
        Some(RanModel::named(id))
    };
    Agent {
        name: name.into(),
        model: last.and_then(ExtTurnRecord::model_ran).or_else(picked),
        account: last.and_then(|last| account_name(deps, last)),
        profile: None,
    }
}

/// The name of the account a turn ran on, when its family has several.
fn account_name(deps: &Deps, record: &ExtTurnRecord) -> Option<String> {
    let account = record.account.as_ref()?;
    let listed = deps.accounts_facade.last_listed(account.family())?;
    account.name.clone().filter(|_| listed.several)
}

/// Store the move before the chat moves. The caller holds the session lock,
/// as for every function here but [`note_given`].
pub(crate) async fn open(
    deps: &Deps,
    session_id: &str,
    details: Details,
    follows: bool,
) -> Result<(), HarnessError> {
    let before = read(deps, session_id).await?;
    let older = parse(session_id, &before).and_then(|row| row.that_led_to(&details.from));
    let mut owes_mode = Vec::new();
    if follows {
        owes_mode.push(details.to.clone());
    }
    let row = Row {
        entry_id: crate::ids::switch_entry_id(),
        details,
        older: older.map(Box::new),
        written: false,
        shown: false,
        next: Next::Again,
        asked: false,
        command: false,
        owes_mode,
    };
    swap(deps, session_id, &before, json!(row)).await
}

/// The chat did not move: what was stored before counts again.
pub(crate) async fn undo(deps: &Deps, session_id: &str) {
    let undone = async {
        let now = read(deps, session_id).await?;
        let older = parse(session_id, &now).and_then(|row| row.older);
        swap(deps, session_id, &now, json!(older)).await
    };
    if let Err(error) = undone.await {
        // It names a harness the chat never went to: the next turn and the next
        // move look past it ([`Row::that_led_to`]).
        tracing::warn!(session_id, %error, "handover: the stored move was not undone");
    }
}

/// All the person had always allowed in the chat has ended: kept with the move
/// at once, so a line that is written late says it too.
pub(crate) async fn approvals_ended(deps: &Deps, session_id: &str) {
    let noted = async {
        let before = read(deps, session_id).await?;
        let Some(mut row) = parse(session_id, &before) else {
            return Ok(());
        };
        row.details.approvals_ended = true;
        swap(deps, session_id, &before, json!(row)).await
    };
    if let Err(error) = noted.await {
        tracing::warn!(session_id, %error, "handover: that the approvals ended is not noted");
    }
}

/// The chat moved: write its line.
pub(crate) async fn moved(deps: &Deps, session_id: &str, approvals_ended: bool) {
    let Some(mut row) = load(deps, session_id).await else {
        return;
    };
    row.details.approvals_ended = approvals_ended;
    show(deps, session_id, row).await;
}

/// End the lines of the moves before this one, oldest first: of one whose new
/// agent never got the earlier part before the chat went on, or whose end was
/// not written. One that can't be written stays for the next turn.
async fn end_older(deps: &Deps, session_id: &str, row: &mut Row) {
    let mut moves = Vec::new();
    let mut next = row.older.take();
    while let Some(mut older) = next {
        next = older.older.take();
        moves.push(older);
    }
    for mut older in moves.into_iter().rev() {
        if older.next != Next::Never {
            let name = &older.details.new_agent.name;
            older.details.reason = Some(format!(
                "The chat went on to another agent before {name} got the earlier messages."
            ));
            older.details.state = State::Failed;
            older.details.now = Some(row.details.to.clone());
            older.next = Next::Never;
            older.shown = false;
        }
        if !older.shown {
            write_line(deps, session_id, &mut older).await;
        }
        if !older.shown {
            older.older = row.older.take();
            row.older = Some(older);
        }
    }
}

/// The chat did not move, after its old agent may have let go, or nobody can
/// say whether it did (`known` false): a line of its own type, for a client that
/// knows only the old entry reads every one of that type as a move. Tried again
/// with nothing written in between, the same line tells the newest reason.
pub(crate) async fn not_moved(
    deps: &Deps,
    session_id: &str,
    mut details: Details,
    reason: &str,
    known: bool,
) {
    details.state = State::Failed;
    details.now = known.then(|| details.from.clone());
    details.reason = Some(one_line(reason));
    details.message = sentence(&details, Next::Never);
    let message = entry(SWITCH_FAILED_ENTRY, &details);
    let session = deps.session().await;
    let last = session.last_entry(session_id).await.ok().flatten();
    let same = last.filter(|last| {
        let told = &last["message"]["details"];
        last["message"]["custom_type"] == SWITCH_FAILED_ENTRY
            && told["from"] == details.from
            && told["to"] == details.to
    });
    let wrote = match same.as_ref().and_then(|last| last["entry_id"].as_str()) {
        Some(entry_id) => {
            session
                .update_custom_message(session_id, entry_id, &message)
                .await
        }
        None => {
            let (message, entry_id) =
                (AgentMessage::Custom(message), crate::ids::switch_entry_id());
            session
                .append(session_id, &message, Some(&entry_id), None, None)
                .await
                .map(|_| ())
        }
    };
    if let Err(error) = wrote {
        tracing::warn!(session_id, %error, "handover: the failed move's line was not written");
    }
}

/// A turn is about to start in `harness`: a line that is missing or behind is
/// written, before the person's message, and a move that failed is under way
/// again. `message` is the turn's; a retry without one keeps the last turn's.
pub(crate) async fn turn_starts(
    deps: &Deps,
    session_id: &str,
    harness: &str,
    model: Option<&str>,
    message: Option<&AgentMessage>,
) {
    let Some(before) = load(deps, session_id).await else {
        return;
    };
    let Some(mut row) = before.clone().that_led_to(harness) else {
        return;
    };
    if row.details.from == III {
        // Left when its removal failed, or the harness stopped, after the move.
        let left = crate::functions::switch_iii::forget_leftover(deps, session_id).await;
        if let Err(error) = left {
            tracing::warn!(session_id, %error, "handover: iii's turn record not cleared");
        }
    }
    if row.next != Next::Never {
        row.details.state = State::HandingOver;
        row.details.reason = None;
        row.asked = false;
        if let Some(message) = message {
            row.command = is_command(message);
        }
        // What was given counts on only while it may have been read. iii's
        // agent is given it once, and it stays in the chat.
        if row.next == Next::Again && harness != III {
            row.details.earlier = None;
        }
        if let Some(model) = model {
            row.details.new_agent.model = Some(RanModel::named(model));
        }
    }
    if row.details != before.details || !row.shown || row.older.is_some() {
        show(deps, session_id, row).await;
    } else if row != before {
        let kept = async {
            let stored = read(deps, session_id).await?;
            swap(deps, session_id, &stored, json!(row)).await
        };
        if let Err(error) = kept.await {
            tracing::warn!(session_id, %error, "handover: the move's state was not stored");
        }
    }
}

/// [`turn_starts`] of iii's own loop. Its window opens at the line of the move
/// ([`crate::earlier_part`]), so without that line there is no turn: `Err`.
pub(crate) async fn iii_turn_starts(
    deps: &Deps,
    session_id: &str,
    model: &str,
    message: &AgentMessage,
) -> Result<(), HarnessError> {
    turn_starts(deps, session_id, III, Some(model), Some(message)).await;
    let row = parse(session_id, &read(deps, session_id).await?);
    if row.is_some_and(|row| row.details.to == III && !row.written) {
        return Err(HarnessError::State(
            "This chat came to iii, and the line that says so could not be written. Send the message again in a moment.".into(),
        ));
    }
    Ok(())
}

/// Whether an agent reads the message as a command, as its worker tells it.
fn is_command(message: &AgentMessage) -> bool {
    let AgentMessage::User(user) = message else {
        return false;
    };
    let text = user.content.iter().find_map(|block| match block {
        ContentBlock::Text { text } => Some(text),
        _ => None,
    });
    text.is_some_and(|text| text.trim_start().starts_with('/'))
}

/// The harness rendered the earlier part for the chat's agent: how much it is.
/// A client that opens the line asks for the same text, which counts for
/// nothing. Best effort, and without the session lock, as the render is.
pub(crate) async fn note_given(
    deps: &Deps,
    caller: &RelayCaller,
    session_id: &str,
    before_entry_id: &str,
    given: Option<&Handoff>,
) {
    let noted = async {
        let before = read(deps, session_id).await?;
        let Some(mut row) = parse(session_id, &before).filter(|row| row.next != Next::Never) else {
            return Ok(());
        };
        if !asks_for_its_agent(deps, caller, session_id, &row).await? {
            return Ok(());
        }
        row.give(before_entry_id, given);
        swap(deps, session_id, &before, json!(row)).await
    };
    if let Err(error) = noted.await {
        tracing::warn!(session_id, %error, "handover: how much was given is not noted");
    }
}

/// [`note_given`] for iii's own agent, whose turn made the text itself.
pub(crate) async fn iii_was_given(
    deps: &Deps,
    session_id: &str,
    before_entry_id: &str,
    given: Option<&Handoff>,
) {
    let noted = async {
        let before = read(deps, session_id).await?;
        let owed = |row: &Row| {
            row.next != Next::Never && row.details.to == III && !before_entry_id.is_empty()
        };
        let Some(mut row) = parse(session_id, &before).filter(owed) else {
            return Ok(());
        };
        row.give(before_entry_id, given);
        swap(deps, session_id, &before, json!(row)).await
    };
    if let Err(error) = noted.await {
        tracing::warn!(session_id, %error, "handover: how much was given is not noted");
    }
}

/// Whether the caller is the worker that runs the new agent's turn now. An
/// engine that does not say who calls (before 0.27) leaves the running turn to
/// decide.
async fn asks_for_its_agent(
    deps: &Deps,
    caller: &RelayCaller,
    session_id: &str,
    row: &Row,
) -> Result<bool, HarnessError> {
    let running = crate::functions::ext_turn::get_record(deps, session_id)
        .await?
        .filter(|turn| turn.status == TurnStatus::Running && turn.harness == row.details.to);
    let Some(turn) = running else {
        return Ok(false);
    };
    if caller.worker_id.is_none() {
        return Ok(true);
    }
    let own = format!("{}{TURN_SUFFIX}", turn.namespace);
    crate::ask_store::is_registrant(deps, caller, &own).await
}

/// What a report or a turn's end says about the earlier part. `ended` is how
/// the turn ended, with the reason a person reads; `None` while it runs.
pub(crate) async fn heard(
    deps: &Deps,
    record: &ExtTurnRecord,
    told: Option<EarlierPart>,
    ended: Option<(TurnStatus, Option<&str>)>,
) {
    if told.is_none() && ended.is_none() {
        return;
    }
    let session_id = record.session_id.as_str();
    let Some(mut row) = load(deps, session_id).await else {
        return;
    };
    // Each turn there carried it, and one whose worker can't keep it fails.
    let completed = ended.is_some_and(|(status, _)| status == TurnStatus::Completed);
    if completed && row.owes_mode.contains(&record.harness) {
        row.owes_mode.clear();
        keep(deps, session_id, row.clone()).await;
    }
    if !row.is_open_to(&record.harness) {
        return;
    }
    let ran = Agent {
        model: record.model_ran(),
        account: account_name(deps, record),
        ..Agent::default()
    };
    tell(deps, session_id, row, ran, told, ended).await;
}

/// Whether the last move on `path` went to iii and is not done yet, as its line
/// says.
pub(crate) fn is_open(path: &[LoadedEntry]) -> bool {
    let line = path.iter().rev().find_map(crate::handoff::move_of);
    line.is_some_and(|line| {
        line["to"] == III && matches!(line["state"].as_str(), Some("handing_over" | "failed"))
    })
}

/// [`heard`] for iii's own loop.
pub(crate) async fn iii_heard(
    deps: &Deps,
    record: &TurnRecord,
    told: EarlierPart,
    ended: Option<(TurnStatus, Option<&str>)>,
) {
    let session_id = record.session_id.as_str();
    let Some(row) = owed_to(deps, session_id, III).await else {
        return;
    };
    let ran = Agent {
        model: crate::functions::switch_iii::ran_model(deps, &record.options).await,
        ..Agent::default()
    };
    tell(deps, session_id, row, ran, Some(told), ended).await;
}

/// The chat's move to `harness`, while its line does not say how it ended.
async fn owed_to(deps: &Deps, session_id: &str, harness: &str) -> Option<Row> {
    let row = load(deps, session_id).await;
    row.filter(|row| row.is_open_to(harness))
}

/// Bring the line up to what a turn on `ran` told, or how it ended.
async fn tell(
    deps: &Deps,
    session_id: &str,
    mut row: Row,
    ran: Agent,
    told: Option<EarlierPart>,
    ended: Option<(TurnStatus, Option<&str>)>,
) {
    let ended_as = ended.map(|(status, _)| status);
    let Some((state, next)) = verdict(told, ended_as, &row) else {
        return;
    };
    let started_with = row.details.new_agent.model.take();
    row.details.new_agent.model = ran.model.or(started_with);
    row.details.new_agent.account = ran.account;
    row.details.state = state;
    row.next = next;
    row.details.reason = (state == State::Failed).then(|| {
        let reason = ended
            .and_then(|(_, reason)| reason)
            .filter(|reason| !reason.trim().is_empty());
        one_line(reason.unwrap_or("Its turn failed."))
    });
    show(deps, session_id, row).await;
}

/// A turn in Claude Code names the move that brought the chat there.
/// Check the worker again in case it changed between turns.
pub(crate) async fn owes_mode(
    deps: &Deps,
    session_id: &str,
    harness: &str,
) -> Result<OwesMode, HarnessError> {
    if harness != crate::skip_permissions::HARNESS {
        return Ok(OwesMode::No);
    }
    let session = deps.session().await;
    let chat = match session.stored(session_id).await {
        Ok(chat) => chat,
        Err(_) => {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            session.stored(session_id).await?
        }
    };
    let Some(chat) = chat.filter(|chat| came_to(&chat.metadata, harness)) else {
        return Ok(OwesMode::No);
    };
    let at = chat.metadata[PAST_KEY]
        .as_array()
        .and_then(|past| past.last())
        .and_then(|last| last["until"].as_i64())
        .unwrap_or_default();
    Ok(
        match crate::functions::harnesses::claude_follows_mode(deps).await {
            None => OwesMode::NoAnswer,
            Some(true) => OwesMode::Since(at),
            Some(false) => OwesMode::NotFollowed,
        },
    )
}

/// Whether a turn in the ACP agent `harness` has to say that the chat's permission mode
/// decides there: from the handover on until one that said so has completed, as
/// a worker may take a turn and then fail to keep it. A copy of a chat that was
/// handed over has no such row, whoever made it, so each of its turns says it:
/// once too often changes nothing. What can't be read counts as owed.
pub(crate) async fn acp_owes_mode(deps: &Deps, session_id: &str, harness: &str) -> bool {
    if !harness.starts_with("acp-") {
        return false;
    }
    let owed = async {
        let stored = read(deps, session_id).await?;
        let row = parse(session_id, &stored).and_then(|row| row.that_led_to(harness));
        if row.is_some_and(|row| row.owes_mode.iter().any(|owed| owed == harness)) {
            return Ok(Some(true));
        }
        if !stored.is_null() && Row::deserialize(&stored).is_err() {
            return Ok(None);
        }
        let copied = match deps.session().await.origin(session_id).await? {
            Some((Some(_), metadata)) => metadata
                .get(PAST_KEY)
                .and_then(Value::as_array)
                .and_then(|past| past.last())
                .is_some_and(|last| {
                    last["to"] == harness
                        && last["harness"]
                            .as_str()
                            .is_some_and(|from| between_acp_agents(from, harness))
                }),
            _ => false,
        };
        Ok::<_, HarnessError>((!copied).then_some(false))
    };
    match owed.await {
        Ok(Some(owed)) => return owed,
        Ok(None) => {}
        Err(error) => {
            tracing::warn!(session_id, %error, "handover: whether the mode is still to be told was not read");
        }
    }
    crate::functions::harnesses::follows_chat_mode(deps, harness).await != Some(false)
}

/// Whether the chat's last move, as far as it is still told, was to `harness`.
pub(crate) async fn went_to(deps: &Deps, session_id: &str, harness: &str) -> bool {
    let row = load(deps, session_id).await;
    row.is_some_and(|row| row.that_led_to(harness).is_some())
}

/// The chat is deleted.
pub(crate) async fn forget(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let before = read(deps, session_id).await?;
    if before.is_null() {
        return Ok(());
    }
    swap(deps, session_id, &before, Value::Null).await
}

/// How the move stands after a report; `None` leaves it as it is. A worker
/// that says nothing of the earlier part (`told` absent) is an older one: a
/// turn that completed after it asked for the part has read it. So has one that
/// was given it in a turn that failed or was stopped and does not ask again in
/// a later one that completes, a command aside: that worker counts it as
/// delivered.
fn verdict(
    told: Option<EarlierPart>,
    ended: Option<TurnStatus>,
    row: &Row,
) -> Option<(State, Next)> {
    let failed = ended == Some(TurnStatus::Failed);
    let completed = ended == Some(TurnStatus::Completed);
    let maybe_read = row.next == Next::Unknown;
    let stopped = ended == Some(TurnStatus::Cancelled);
    match told {
        Some(EarlierPart::Taken) => Some((State::Done, Next::Never)),
        Some(EarlierPart::Refused) => Some((State::Failed, Next::Never)),
        None if completed && (row.asked || maybe_read && !row.command) => {
            Some((State::Done, Next::Never))
        }
        None if failed && (row.asked || maybe_read) => Some((State::Failed, Next::Unknown)),
        None if stopped && row.asked => Some((State::HandingOver, Next::Unknown)),
        _ => failed.then_some((State::Failed, Next::Again)),
    }
}

/// Write the line and keep the row until the worker has the mode too.
async fn show(deps: &Deps, session_id: &str, mut row: Row) {
    end_older(deps, session_id, &mut row).await;
    write_line(deps, session_id, &mut row).await;
    keep(deps, session_id, row).await;
}

/// Store the row, or drop it once nothing is left to say or to tell.
async fn keep(deps: &Deps, session_id: &str, row: Row) {
    let settled = row.next == Next::Never && row.shown && row.older.is_none();
    let after = if settled && row.owes_mode.is_empty() {
        Value::Null
    } else {
        json!(row)
    };
    let kept = async {
        let before = read(deps, session_id).await?;
        swap(deps, session_id, &before, after).await
    };
    if let Err(error) = kept.await {
        tracing::warn!(session_id, %error, "handover: the move's state was not stored");
    }
}

/// Append the row's entry, or bring it up to date. A chat that moved says who
/// runs it without its line, so a failed write only leaves it to the next turn.
async fn write_line(deps: &Deps, session_id: &str, row: &mut Row) {
    row.details.message = sentence(&row.details, row.next);
    let message = entry(SWITCH_ENTRY, &row.details);
    let session = deps.session().await;
    let wrote = if row.written {
        session
            .update_custom_message(session_id, &row.entry_id, &message)
            .await
    } else {
        let message = AgentMessage::Custom(message);
        session
            .append(session_id, &message, Some(&row.entry_id), None, None)
            .await
            .map(|_| ())
    };
    row.shown = wrote.is_ok();
    row.written |= wrote.is_ok();
    if let Err(error) = wrote {
        tracing::warn!(session_id, %error, "handover: the line was not written");
    }
}

fn entry(custom_type: &str, details: &Details) -> CustomMessage {
    CustomMessage {
        role: CustomRoleTag::Custom,
        custom_type: custom_type.into(),
        content: vec![ContentBlock::Text {
            text: details.message.clone(),
        }],
        display: None,
        details: Some(json!(details)),
        timestamp: AgentMessage::now_ms(),
    }
}

/// The entry as one plain sentence or two.
fn sentence(details: &Details, next: Next) -> String {
    let (old, new) = (called(&details.old_agent), called(&details.new_agent));
    let name = &details.new_agent.name;
    let mut said = match details.state {
        State::HandingOver => format!("Handing over from {old} to {new}."),
        State::Done => format!(
            "Handed over from {old} to {new}.{}",
            details
                .earlier
                .as_ref()
                .map(|earlier| given(name, earlier))
                .unwrap_or_default()
        ),
        State::Failed => {
            let reason = details.reason.as_deref().unwrap_or_default();
            let old_name = &details.old_agent.name;
            let stands = match details.now.as_deref() {
                None => format!(
                    " It is not known whether the chat is with {old_name} or {name}: its next message shows it."
                ),
                Some(now) if now == details.from => {
                    format!(" The chat is still with {old_name}.")
                }
                Some(now) if now != details.to => String::new(),
                Some(_) => match next {
                    Next::Again => format!(
                        " The chat is with {name} now, which gets the earlier messages with the next message."
                    ),
                    Next::Unknown => format!(" The chat is with {name} now."),
                    Next::Never => {
                        format!(" The chat is with {name} now, without the earlier messages.")
                    }
                },
            };
            format!("Handing over from {old} to {new} failed: {reason}{stands}")
        }
    };
    if details.state != State::Failed {
        said += &staying(details);
    }
    if details.approvals_ended {
        let old = &details.old_agent.name;
        said += &format!(" What you had always allowed {old} in this chat has ended.");
    }
    if let Some(permissions) = &details.permissions {
        said += &format!(" {permissions}");
    }
    said
}

/// What stays with the old agent, or does not come back to iii, in words.
fn staying(details: &Details) -> String {
    let old = &details.old_agent;
    let mut said = String::new();
    if let Some(kinds) = named(&details.left_behind, old.profile.as_deref()) {
        said += &format!(" Not taken along from {}: {kinds}.", old.name);
    }
    if let Some(back) = &details.not_brought_back
        && let Some(kinds) = named(&back.kinds, back.profile.as_deref())
    {
        let new = &details.new_agent.name;
        said += &format!(" Chosen in {new} before and not brought back: {kinds}.");
    }
    said
}

/// `the profile Reviewer, the instructions and the skills`; a kind without any
/// words is left out.
fn named(kinds: &[String], profile: Option<&str>) -> Option<String> {
    let named = |kind: &String| {
        Some(match kind.as_str() {
            "profile" => match profile {
                Some(name) => format!("the profile {name}"),
                None => "the profile".into(),
            },
            "instructions" => "the instructions".into(),
            "skills" => "the skills".into(),
            "hooks" => "the hooks".into(),
            _ => return None,
        })
    };
    let mut kinds: Vec<String> = kinds.iter().filter_map(named).collect();
    let last = kinds.pop()?;
    Some(if kinds.is_empty() {
        last
    } else {
        format!("{} and {last}", kinds.join(", "))
    })
}

/// `Codex (GPT-6 Astra, account Work)`.
fn called(agent: &Agent) -> String {
    let model = agent
        .model
        .as_ref()
        .map(|model| model.name.as_ref().unwrap_or(&model.id).clone());
    let account = agent.account.as_ref().map(|name| format!("account {name}"));
    let more: Vec<String> = model.into_iter().chain(account).collect();
    if more.is_empty() {
        agent.name.clone()
    } else {
        format!("{} ({})", agent.name, more.join(", "))
    }
}

fn given(name: &str, earlier: &Earlier) -> String {
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    if earlier.messages + earlier.calls + earlier.left_out == 0 {
        return " There was nothing earlier to hand over.".into();
    }
    let mut text = format!(" {name} got {}", count(earlier.messages, "earlier message"));
    if earlier.calls > 0 {
        text.push_str(&format!(" and {}", count(earlier.calls, "call")));
    }
    if earlier.left_out > 0 {
        let were = if earlier.left_out == 1 { "was" } else { "were" };
        let items = count(earlier.left_out, "item");
        text.push_str(&format!("; {items} {were} left out for size"));
    }
    text + "."
}

/// A reason on one line, cut, and ending as a sentence does.
fn one_line(reason: &str) -> String {
    let line = reason.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = line.chars().take(REASON_CHARS).collect();
    if cut.len() < line.len() {
        cut + "…"
    } else if cut.ends_with(['.', '!', '?', '…']) {
        cut
    } else {
        cut + "."
    }
}

/// The name of `harness` in the move that brought the chat there.
pub(crate) async fn name_of(deps: &Deps, session_id: &str, harness: &str) -> Option<String> {
    let row = load(deps, session_id).await?.that_led_to(harness)?;
    Some(row.details.new_agent.name)
}

async fn read(deps: &Deps, session_id: &str) -> Result<Value, HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    crate::state::state_get(&deps.iii, SCOPE, session_id, timeout).await
}

fn parse(session_id: &str, value: &Value) -> Option<Row> {
    if value.is_null() {
        return None;
    }
    Row::deserialize(value)
        .inspect_err(|error| tracing::warn!(session_id, %error, "handover: unreadable row"))
        .ok()
}

/// The chat's row; one that cannot be read never holds a turn back.
async fn load(deps: &Deps, session_id: &str) -> Option<Row> {
    match read(deps, session_id).await {
        Ok(value) => parse(session_id, &value),
        Err(error) => {
            tracing::warn!(session_id, %error, "handover: the row was not read");
            None
        }
    }
}

/// Replace the row that was read as `before` (null: none); null drops it.
async fn swap(
    deps: &Deps,
    session_id: &str,
    before: &Value,
    after: Value,
) -> Result<(), HarnessError> {
    let timeout = deps.cfg().await.session_timeout_ms;
    let expected = (!before.is_null()).then(|| before.clone());
    match crate::state::cas_value(&deps.iii, SCOPE, session_id, expected, after, timeout).await? {
        None => Ok(()),
        Some(_) => Err(HarnessError::State(format!(
            "the {SCOPE} row of session {session_id} changed meanwhile"
        ))),
    }
}

#[cfg(test)]
#[path = "handover_tests.rs"]
mod tests;
