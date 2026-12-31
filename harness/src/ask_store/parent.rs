//! A sub-agent's question goes to the agent that started it before it goes to
//! the person: that agent often knows the answer from the task. It answers, or
//! passes the question on, with `harness::ask::reply-to-child`, which only the
//! turn loop runs, for the turn's own session.
//!
//! The parent never has to do anything for the question to reach the person:
//! it goes there when the parent cannot be asked, when a turn of the parent
//! that was told ends without a reply, when the parent goes away, and after
//! [`ASK_PARENT_MS`]. A child that waits and a parent that waits for the child
//! therefore never wait for each other for good.

use super::*;
use crate::call::ResultData;
use crate::policy::CompiledPolicy;
use crate::types::content::ContentBlock;
use crate::types::turn::{TurnRecord, TurnStatus};

pub const REPLY_ID: &str = "harness::ask::reply-to-child";
pub const REPLY_DESC: &str = "Reply to a question one of your own sub-agents asked, which you got as a \
     message: `answers` when the answer follows from the task or from what the user told you, one \
     entry per question in order (`choice`, `choices` for a multi-select, or `other` in your words), \
     else `ask_user: true` to show the question to the user. Never guess an answer. Always pass on what is \
     about credentials or permissions, publishing, spending money, or changing or deleting data.";

/// How long the parent may take before the person is asked.
pub const ASK_PARENT_MS: i64 = 10 * 60 * 1_000;

/// How long until a question that could not be passed on is tried again.
#[cfg(not(test))]
const PASS_ON_RETRY_MS: i64 = 10_000;
#[cfg(test)]
const PASS_ON_RETRY_MS: i64 = 20;

/// Who an open question waits for, when it is not the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WaitsOn {
    // The agent that started the asking sub-agent (`parent_session_id`).
    Agent,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReplyRequest {
    /// The sub-agent's session, as its question's message names it.
    pub child_session_id: String,
    pub question_id: String,
    /// One entry per question, in order: `header` and the answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answers: Option<Vec<ReplyAnswer>>,
    /// Show the question to the user instead of answering it.
    #[serde(default)]
    pub ask_user: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplyAnswer {
    pub header: String,
    /// One option's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    /// Several options' labels, for a multi-select question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    /// An answer in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReplyOutcome {
    Answered,
    PassedToUser,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReplyResponse {
    pub child_session_id: String,
    pub question_id: String,
    pub outcome: ReplyOutcome,
}

/// The registered handler, reached only by a call outside a turn, where no
/// harness stamp says who calls.
pub async fn direct_handle(_req: ReplyRequest) -> Result<ReplyResponse, HarnessError> {
    Err(invalid(
        "harness::ask::reply-to-child only works inside an agent turn, for a question of that agent's own sub-agent",
    ))
}

/// Whether an agent may answer `entry` at all: a sub-agent's plain question
/// that puts no access, publishing, money or data at stake. Everything else
/// is the person's alone.
fn an_agent_may_answer(entry: &Entry) -> bool {
    entry.parent_session_id.is_some()
        && entry.deliver_to.is_none()
        && entry.card.is_empty()
        && entry.about.class.is_plain()
}

pub(super) fn asks_parent(entry: &Entry) -> bool {
    entry.is_open() && entry.waits_on == Some(WaitsOn::Agent)
}

/// Whom a question of the turn `record` goes to first: the agent that spawned
/// it from a turn, when it can take a message and may call [`REPLY_ID`].
/// `None`, the person, in every other case and whenever that cannot be read.
/// Also for a question whose agent did not say what is at stake (`classed`).
pub(super) async fn first_asked(
    deps: &Deps,
    record: &TurnRecord,
    req: &AskRequest,
    classed: bool,
) -> Option<WaitsOn> {
    let link = record.parent.as_ref()?;
    if !classed || !req.about.class.is_plain() {
        return None;
    }
    shown_whole(&req.questions, &req.about)?;
    let timeout = deps.cfg().await.session_timeout_ms;
    let parent = crate::state::get_turn_unhydrated(&deps.iii, &link.session_id, timeout)
        .await
        .ok()
        .flatten()?;
    // A parent parked on a call (an approval, a child of an old harness) reads
    // nothing until that call ends, which may be this child's end.
    let reads = matches!(parent.status, TurnStatus::Running | TurnStatus::Completed);
    let replies = CompiledPolicy::from(parent.options.functions.as_ref()).allows(REPLY_ID);
    (reads && !parent.abort && replies).then_some(WaitsOn::Agent)
}

/// What marks the message an answer becomes when the parent agent gave it. With
/// an origin the row is no person's for a handoff, memory and search.
pub(super) fn answer_origin(entry: &Entry) -> Option<Value> {
    let by = entry.by.as_ref()?;
    (by.channel == Channel::Agent).then(|| {
        json!({ "parent_answer": {
            "session_id": entry.parent_session_id, "question_id": entry.question_id } })
    })
}

fn wake_id(entry: &Entry) -> String {
    format!("e_childask_{}_{}", entry.session_id, entry.question_id)
}

fn timer_id(session_id: &str, question_id: &str) -> String {
    format!("ask-parent:{session_id}/{question_id}")
}

/// The question whole, as its card shows it. `None` when that is too long for
/// a message: an agent must not answer what it was shown only in part.
fn shown_whole(questions: &[AskQuestion], about: &AskAbout) -> Option<String> {
    let shown = json!({ "questions": questions, "about": about }).to_string();
    let max = crate::functions::observer_deliver::NOTIFICATION_TEXT_MAX;
    (shown.chars().count() <= max).then_some(shown)
}

/// What the parent reads.
fn wake_text(entry: &Entry) -> Option<String> {
    let asked = shown_whole(&entry.questions, &entry.about)?;
    let state = if entry.keep_working {
        "It goes on with other work meanwhile."
    } else {
        "It cannot go on until it is answered."
    };
    Some(format!(
        "[notification] your sub-agent in session {child} asks a question. {state}\n{asked}\nReply with {REPLY_ID} {{\"child_session_id\":\"{child}\",\"question_id\":\"{question}\", …}}: `answers` when the answer follows from the task or from what the user told you, else `ask_user: true` to show it to the user. Do not guess. Always pass on a question about credentials or permissions, publishing, spending money, or changing or deleting data. If your turn ends without a reply, the user is asked.",
        child = entry.session_id,
        question = entry.question_id,
    ))
}

/// [`tell_parent`] in the background: the caller may hold the child's session
/// lock, and the message takes the parent's.
pub(super) fn tell_parent_later(deps: &Deps, entry: &Entry) {
    let (deps, session, question) = (
        deps.clone(),
        entry.session_id.clone(),
        entry.question_id.clone(),
    );
    tokio::spawn(async move {
        if let Err(error) = tell_parent(&deps, &session, &question).await {
            tracing::warn!(session_id = %session, %error, "could not ask a sub-agent's parent; asking the person");
            pass_on_logged(&deps, &session, &question).await;
        }
    });
}

/// Send the parent the question once. Also run at boot: a parent already told
/// whose turn is over will not reply, so the person is asked.
async fn tell_parent(deps: &Deps, session_id: &str, question_id: &str) -> Result<(), HarnessError> {
    let Some(entry) = find(deps, session_id, question_id).await? else {
        return Ok(());
    };
    let Some(parent) = entry
        .parent_session_id
        .clone()
        .filter(|_| asks_parent(&entry))
    else {
        return Ok(());
    };
    // First: what follows can fail, or wait for the parent's session lock.
    let deadline = entry.asked_at.saturating_add(ASK_PARENT_MS);
    arm_deadline(deps, session_id, question_id, deadline);
    let wake = wake_id(&entry);
    let timeout = deps.cfg().await.session_timeout_ms;
    let queued = crate::state::list_queued(&deps.iii, &parent, timeout)
        .await?
        .iter()
        .any(|row| row.entry_id == wake);
    if !queued && deps.session().await.entry(&parent, &wake).await?.is_some() {
        let turn = crate::state::get_turn_unhydrated(&deps.iii, &parent, timeout).await?;
        if turn.is_none_or(|turn| !still_replies(&turn)) {
            return pass_on(deps, session_id, question_id).await;
        }
    } else if !queued {
        let Some(text) = wake_text(&entry) else {
            return pass_on(deps, session_id, question_id).await;
        };
        let origin = json!({ "notification": true, "child_question": {
            "session_id": entry.session_id, "question_id": entry.question_id } });
        crate::stack::boxed(|| {
            crate::functions::send::inject(
                deps,
                &parent,
                AgentMessage::user_text(text),
                Some(&wake),
                Some(&origin),
            )
        })
        .await?;
    }
    // Closed or passed on while the message was on its way.
    match find(deps, session_id, question_id).await? {
        Some(current) if asks_parent(&current) => {}
        _ => cancel_wake(deps, &entry).await,
    }
    Ok(())
}

/// Whether the parent's turn may still reply: it runs, a turn follows it, or it
/// ended on a question of its own, whose answer it may need for this one.
fn still_replies(turn: &TurnRecord) -> bool {
    !turn.status.is_terminal()
        || turn.continues
        || (turn.status == TurnStatus::Completed && turn.ask_step == Some(turn.step))
}

fn arm_deadline(deps: &Deps, session_id: &str, question_id: &str, at: i64) {
    let (worker, session, question) = (deps.clone(), session_id.to_owned(), question_id.to_owned());
    let id = timer_id(session_id, question_id);
    deps.ask_timers.arm(id, at, async move {
        pass_on_logged(&worker, &session, &question).await;
    });
}

/// Take the parent's message back while it still waits in its queue, and stop
/// the deadline: the question is gone, or the person has it.
pub(super) async fn cancel_wake(deps: &Deps, entry: &Entry) {
    deps.ask_timers
        .cancel(&timer_id(&entry.session_id, &entry.question_id));
    let Some(parent) = entry.parent_session_id.as_deref() else {
        return;
    };
    let timeout = deps.cfg().await.session_timeout_ms;
    let wake = wake_id(entry);
    let taken = async {
        for row in crate::state::list_queued(&deps.iii, parent, timeout).await? {
            if row.entry_id == wake {
                crate::state::swap_queued(&deps.iii, &row, None, timeout).await?;
            }
        }
        Ok::<_, HarnessError>(())
    };
    if let Err(error) = taken.await {
        tracing::warn!(session_id = parent, %error, "could not take back a sub-agent's question");
    }
}

/// Ask the person what waited for the parent; nothing when it no longer did.
async fn pass_on(deps: &Deps, session_id: &str, question_id: &str) -> Result<(), HarnessError> {
    let entry = loop {
        let before = find(deps, session_id, question_id).await?;
        let Some(before) = before.filter(asks_parent) else {
            return Ok(());
        };
        // The person's time to answer starts now.
        let next = Entry {
            waits_on: None,
            expires_at: expiry_from(AgentMessage::now_ms(), before.expires_in_min)?,
            ..before.clone()
        };
        if cas(deps, Some(&before), &next).await? {
            break next;
        }
    };
    arm(deps, &entry);
    announce(deps, crate::events::ON_ASK_FN, &entry).await;
    crate::needs_you::note_ask(deps, session_id, question_id).await;
    cancel_wake(deps, &entry).await;
    show_waiting_later(deps, session_id);
    Ok(())
}

/// [`show_waiting_for_person`] in the background: it takes the child's session
/// lock. Also run at boot, for a pass-on that a crash cut short.
pub(super) fn show_waiting_later(deps: &Deps, session_id: &str) {
    let (deps, session) = (deps.clone(), session_id.to_owned());
    tokio::spawn(async move {
        if let Err(error) = show_waiting_for_person(&deps, &session).await {
            tracing::warn!(session_id = %session, %error, "a sub-agent's status does not say that it waits for the person");
        }
    });
}

async fn pass_on_logged(deps: &Deps, session_id: &str, question_id: &str) {
    if let Err(error) = pass_on(deps, session_id, question_id).await {
        tracing::warn!(session_id, question_id, %error, "could not pass a sub-agent's question to the person; trying again");
        let again = AgentMessage::now_ms() + PASS_ON_RETRY_MS;
        arm_deadline(deps, session_id, question_id, again);
    }
}

async fn show_waiting_for_person(deps: &Deps, session_id: &str) -> Result<(), HarnessError> {
    let _guard = deps.locks.guard(session_id).await;
    let timeout = deps.cfg().await.session_timeout_ms;
    if let Some(mut record) =
        crate::state::get_turn_unhydrated(&deps.iii, session_id, timeout).await?
        && record.status.is_terminal()
        && record.ask_of_agent
        && waits_for_answer(deps, session_id).await? == Some(Awaited::Person)
    {
        record.ask_of_agent = false;
        crate::state::put_turn(&deps.iii, &record, timeout).await?;
        crate::session_status::project(&deps.session().await, &record).await;
    }
    Ok(())
}

/// A turn of `parent` ended: the person is asked what it was told and did not
/// reply to. In the background, since the caller holds the parent's lock.
pub(crate) fn parent_turn_ended(deps: &Deps, parent: &TurnRecord) {
    // A stop withdraws the questions of the whole tree itself.
    if still_replies(parent) || parent.status == TurnStatus::Cancelled {
        return;
    }
    let (deps, session, ended_at) = (deps.clone(), parent.session_id.clone(), parent.updated_at);
    tokio::spawn(async move { pass_on_all(&deps, &session, Some(ended_at)).await });
}

/// The session of an agent whose sub-agents live on was deleted.
pub(crate) async fn parent_deleted(deps: &Deps, parent: &str) {
    pass_on_all(deps, parent, None).await;
}

/// Pass on what waits for `parent`: with `ended_at`, only the questions it was
/// told before its turn ended then. A later one gets a turn of its own.
async fn pass_on_all(deps: &Deps, parent: &str, ended_at: Option<i64>) {
    let entries = match all(deps).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(session_id = parent, %error, "could not list the questions an agent left without a reply");
            return;
        }
    };
    let left: Vec<Entry> = entries
        .into_iter()
        .filter(|e| asks_parent(e) && e.parent_session_id.as_deref() == Some(parent))
        .collect();
    if left.is_empty() {
        return;
    }
    if ended_at.is_some() {
        // Told again meanwhile: the turn that runs now has the question.
        let timeout = deps.cfg().await.session_timeout_ms;
        let turn = crate::state::get_turn_unhydrated(&deps.iii, parent, timeout).await;
        if matches!(turn, Ok(Some(turn)) if still_replies(&turn)) {
            return;
        }
    }
    for entry in left {
        if let Some(ended_at) = ended_at {
            // Unreadable: the deadline still passes it on.
            let told = deps.session().await.entry(parent, &wake_id(&entry)).await;
            let told_at = told
                .ok()
                .flatten()
                .and_then(|e| e["message"]["timestamp"].as_i64());
            if told_at.is_none_or(|at| at > ended_at) {
                continue;
            }
        }
        pass_on_logged(deps, &entry.session_id, &entry.question_id).await;
    }
}

/// `harness::ask::reply-to-child` from the turn `parent`, whose session the
/// harness knows and the arguments cannot name.
pub(crate) async fn reply(deps: &Deps, parent: &TurnRecord, args: &Value) -> ResultData {
    match try_reply(deps, parent, args).await {
        Ok(response) => {
            let text = match response.outcome {
                ReplyOutcome::Answered => {
                    "Answered. Your sub-agent goes on; its end notifies you as before."
                }
                ReplyOutcome::PassedToUser => {
                    "The user is asked now. The answer goes to your sub-agent directly; its end notifies you as before."
                }
            };
            ResultData {
                content: vec![ContentBlock::text(text)],
                is_error: false,
                details: json!(response),
            }
        }
        Err(error) => crate::ask::refused(&error.to_string()),
    }
}

async fn try_reply(
    deps: &Deps,
    parent: &TurnRecord,
    args: &Value,
) -> Result<ReplyResponse, HarnessError> {
    let req: ReplyRequest = serde_json::from_value(args.clone())
        .map_err(|error| invalid(format!("invalid {REPLY_ID} arguments: {error}")))?;
    if req.ask_user == req.answers.is_some() {
        return Err(invalid("give answers or ask_user: true, not both"));
    }
    let entry = find(deps, &req.child_session_id, &req.question_id)
        .await?
        .filter(|entry| entry.parent_session_id.as_deref() == Some(parent.session_id.as_str()))
        .ok_or_else(|| invalid("no sub-agent you started asked that question"))?;
    if !an_agent_may_answer(&entry) {
        return Err(invalid("only the user may answer this question"));
    }
    let done = |outcome| ReplyResponse {
        child_session_id: req.child_session_id.clone(),
        question_id: req.question_id.clone(),
        outcome,
    };
    let answers: Option<Vec<Answer>> = req.answers.as_ref().map(|answers| {
        answers
            .iter()
            .map(|a| Answer {
                header: a.header.clone(),
                choice: a.choice.clone(),
                choices: a.choices.clone(),
                other: a.other.clone(),
                skipped: None,
                attachments: Vec::new(),
            })
            .collect()
    });
    // This step run again after a crash: the reply is in already.
    let by_agent = entry
        .by
        .as_ref()
        .is_some_and(|by| by.channel == Channel::Agent);
    if answers.is_some() && by_agent && entry.answers == answers {
        return Ok(done(ReplyOutcome::Answered));
    }
    if !entry.is_open() {
        return Err(entry.already_answered());
    }
    if answers.is_none() {
        // Nothing to do when the user is asked already.
        pass_on(deps, &req.child_session_id, &req.question_id).await?;
        return Ok(done(ReplyOutcome::PassedToUser));
    }
    let answer = AnswerRequest {
        session_id: req.child_session_id.clone(),
        question_id: req.question_id.clone(),
        answers,
        dismissed: false,
        by: AnswerBy {
            channel: Channel::Agent,
            user: None,
        },
        turn_id: None,
        secret: None,
    };
    crate::stack::boxed(|| answer_as_given(deps, answer)).await?;
    Ok(done(ReplyOutcome::Answered))
}
