//! Append-only question/answer comments. Harness entries are authoritative;
//! the board mirrors them and retains the decision log after sessions disappear.

use std::sync::Arc;

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::{self, CommentResult};
use crate::events::{self, CommentEvent};
use crate::functions::{self, Ctx};
use crate::remote::Link;
use crate::store::{Answer, Board, Comment, Question, Ticket};

pub const ON_ASK: &str = "kanban::question::on-ask";
const ON_ASK_SOURCE: &str = "harness::on-ask";
pub const ON_SETTLED: &str = "kanban::question::on-ask-settled";
/// How a client of a team board puts its own harness's questions on it: a
/// question lives in the harness of the machine that asks, the card on the
/// server.
pub const MIRROR_FN: &str = "kanban::question::mirror";
/// The error code of an answer to a question another machine's harness holds.
pub const ASKED_ELSEWHERE: &str = "ASKED_ELSEWHERE";
const RECONCILE_RETRY: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AskOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub recommended: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AskQuestion {
    pub header: String,
    pub question: String,
    #[serde(default)]
    pub multi_select: bool,
    #[serde(default)]
    pub options: Vec<AskOption>,
    /// `false` on a harness worker's question that takes only its options.
    #[serde(default = "yes", skip_serializing_if = "is_true")]
    pub free_text: bool,
}

fn yes() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AskAbout {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default)]
    pub blocks: Vec<String>,
    #[serde(default = "scope")]
    pub class: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

fn scope() -> String {
    "scope".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnswerBy {
    pub channel: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnswerOutcome {
    Answered,
    Dismissed,
    Withdrawn,
    ExpiredDefault,
    NotDelivered,
}

impl AnswerOutcome {
    fn state(self) -> &'static str {
        match self {
            Self::Answered => "answered",
            Self::Dismissed => "dismissed",
            Self::Withdrawn => "withdrawn",
            Self::ExpiredDefault => "expired_default",
            Self::NotDelivered => "not_delivered",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AskState {
    Open,
    Answering,
    Answered,
    Dismissed,
    Withdrawn,
    Expired,
}

/// The whole stored entry carried by both harness events and its list API.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AskEntry {
    #[serde(flatten)]
    pub question: Question,
    #[serde(default)]
    pub asked_by: Option<String>,
    pub state: AskState,
    #[serde(default)]
    pub answer_text: Option<String>,
    #[serde(default)]
    pub by: Option<AnswerBy>,
    #[serde(default)]
    pub outcome: Option<AnswerOutcome>,
    #[serde(default)]
    pub settled_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct AskPage {
    entries: Vec<AskEntry>,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct Delivery {
    input: AskEntry,
}

fn reply<'a>(ticket: &'a Ticket, comment: &Comment) -> Option<&'a Comment> {
    ticket
        .comments
        .iter()
        .find(|reply| reply.parent_id.as_deref() == Some(&comment.id) && reply.answer.is_some())
}

pub fn open_questions(ticket: &Ticket) -> u64 {
    ticket
        .comments
        .iter()
        .filter(|comment| comment.question.is_some() && reply(ticket, comment).is_none())
        .count() as u64
}

fn question_body(question: &Question) -> String {
    question
        .questions
        .iter()
        .map(|q| {
            let mut text = format!("⛔ Needs you — {}: {}", q.header, q.question);
            if let Some(why) = question.about.as_ref().and_then(|about| about.why.as_ref()) {
                text.push_str(&format!("\n{why}"));
            }
            for option in &q.options {
                text.push_str(&format!("\n- {}", option.label));
                if let Some(description) = option.description.as_ref().filter(|s| !s.is_empty()) {
                    text.push_str(&format!(": {description}"));
                }
                if option.recommended {
                    text.push_str(" (recommended)");
                }
            }
            text
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn append(
    ticket: &mut Ticket,
    question: Option<Question>,
    answer: Option<Answer>,
    parent_id: Option<String>,
    recorded_by: Option<String>,
    question_author: Option<String>,
    times: (&str, &str),
) -> CommentResult {
    let (created_at, at) = times;
    let (body, author) = match (&question, &answer) {
        (Some(question), _) => (
            question_body(question),
            question_author
                .or_else(|| recorded_by.clone())
                .unwrap_or_else(|| question.session_id.clone()),
        ),
        (_, Some(answer)) => (
            answer.answer_text.clone(),
            answer
                .by
                .as_ref()
                .map(|by| by.user.clone().unwrap_or_else(|| by.channel.clone()))
                .unwrap_or_else(|| "harness".into()),
        ),
        _ => unreachable!("question comments carry a question or an answer"),
    };
    let comment = Comment {
        id: board::new_id(),
        ticket_id: ticket.id.clone(),
        parent_id,
        body,
        author,
        created_at: created_at.to_string(),
        question,
        answer,
        recorded_by,
    };
    board::append_comment(ticket, comment, at)
}

fn timestamp(ms: i64) -> Result<String, String> {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
        .ok_or_else(|| format!("invalid harness question timestamp: {ms}"))
}

/// Resolve by the explicit card first, otherwise by session metadata. An
/// existing pair stays on its original card even if the session is relinked.
pub fn mirror(
    board: &mut Board,
    entry: &AskEntry,
    session_ticket: Option<&str>,
    at: &str,
) -> Result<Vec<CommentResult>, String> {
    let question = &entry.question;
    let existing = board.tickets.values().find_map(|ticket| {
        ticket
            .comments
            .iter()
            .find(|comment| {
                comment.recorded_by.is_none()
                    && comment.question.as_ref().is_some_and(|q| {
                        q.session_id == question.session_id && q.question_id == question.question_id
                    })
            })
            .map(|comment| (ticket.id.clone(), comment.id.clone()))
    });
    let (ticket_id, existing_comment) = match existing {
        Some((ticket, comment)) => (ticket, Some(comment)),
        None => {
            let reference = question
                .about
                .as_ref()
                .and_then(|about| about.ticket.as_deref())
                .or(session_ticket);
            let Some(ticket) = reference.and_then(|reference| board::find_ticket(board, reference))
            else {
                return Ok(Vec::new());
            };
            (ticket.id.clone(), None)
        }
    };
    let answer = match entry.state {
        AskState::Answered | AskState::Dismissed | AskState::Withdrawn => {
            let outcome = entry.outcome.ok_or("settled ask is missing outcome")?;
            // Withdrawal has no human answer or attribution in the harness store.
            let (answer_text, by) = if outcome == AnswerOutcome::Withdrawn {
                (
                    entry
                        .answer_text
                        .clone()
                        .unwrap_or_else(|| "Withdrawn by the asker.".into()),
                    entry.by.clone(),
                )
            } else {
                (
                    entry
                        .answer_text
                        .clone()
                        .ok_or("settled ask is missing answer_text")?,
                    Some(entry.by.clone().ok_or("settled ask is missing by")?),
                )
            };
            Some(Answer {
                answer_text,
                by,
                outcome,
            })
        }
        AskState::Open | AskState::Answering | AskState::Expired => None,
    };
    let ticket = board
        .tickets
        .get_mut(&ticket_id)
        .expect("resolved ticket exists");
    let mut added = Vec::new();
    let comment_id = match existing_comment {
        Some(id) => id,
        None => {
            let asked_at = timestamp(question.asked_at)?;
            let result = append(
                ticket,
                Some(question.clone()),
                None,
                None,
                None,
                entry.asked_by.clone(),
                (&asked_at, at),
            );
            let id = result.comment.id.clone();
            added.push(result);
            id
        }
    };
    if let Some(answer) = answer
        && !ticket
            .comments
            .iter()
            .any(|c| c.parent_id.as_deref() == Some(&comment_id) && c.answer.is_some())
    {
        let settled_at = entry
            .settled_at
            .map(timestamp)
            .transpose()?
            .unwrap_or_else(|| at.to_string());
        added.push(append(
            ticket,
            None,
            Some(answer),
            Some(comment_id),
            None,
            None,
            (&settled_at, at),
        ));
    }
    Ok(added)
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct RecordInput {
    /// Ticket uuid or key.
    pub ticket_id: String,
    pub questions: Vec<AskQuestion>,
    pub answer_text: String,
    /// Profile that made this material choice without asking a person.
    pub recorded_by: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub about: Option<AskAbout>,
}

pub fn record(
    board: &mut Board,
    input: RecordInput,
    at: &str,
) -> Result<Vec<CommentResult>, String> {
    if input.recorded_by.trim().is_empty() || input.answer_text.trim().is_empty() {
        return Err("recorded_by and answer_text are required".into());
    }
    if input.questions.is_empty()
        || input
            .questions
            .iter()
            .any(|q| q.header.trim().is_empty() || q.question.trim().is_empty())
    {
        return Err("questions need a header and question".into());
    }
    let ticket = board::find_ticket_mut(board, &input.ticket_id)
        .ok_or_else(|| format!("ticket not found: {}", input.ticket_id))?;
    if ticket.deleted_at.is_some() {
        return Err("cannot record a question on a deleted ticket".into());
    }
    let profile = input.recorded_by.trim().to_string();
    let question = Question {
        session_id: input
            .session_id
            .unwrap_or_else(|| format!("recorded:{profile}")),
        question_id: board::new_id(),
        questions: input.questions,
        about: input.about,
        asked_at: chrono::DateTime::parse_from_rfc3339(at)
            .expect("board write timestamp")
            .timestamp_millis(),
        asked_on: None,
    };
    let root = append(
        ticket,
        Some(question),
        None,
        None,
        Some(profile.clone()),
        None,
        (at, at),
    );
    let answer = append(
        ticket,
        None,
        Some(Answer {
            answer_text: input.answer_text,
            by: Some(AnswerBy {
                channel: "agent".into(),
                user: Some(profile),
            }),
            outcome: AnswerOutcome::Answered,
        }),
        Some(root.comment.id.clone()),
        None,
        None,
        (at, at),
    );
    Ok(vec![root, answer])
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
pub struct ListInput {
    /// open, answered, dismissed, withdrawn, expired_default, not_delivered or recorded.
    #[serde(default)]
    pub state: Option<String>,
    /// Project id or name; empty string selects no project.
    #[serde(default)]
    pub project: Option<String>,
    /// Release id or name; empty string selects no release.
    #[serde(default)]
    pub release: Option<String>,
    /// Default 100, maximum 500.
    #[serde(default)]
    pub limit: Option<usize>,
    /// Continue after this question comment id from the preceding page.
    #[serde(default)]
    pub cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct QuestionView {
    pub comment: Comment,
    pub state: String,
    pub answer: Option<Comment>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct QuestionList {
    pub questions: Vec<QuestionView>,
    pub count: usize,
    pub cursor: Option<String>,
}

pub fn list(board: &Board, input: &ListInput) -> Result<QuestionList, String> {
    let filter = board::TicketFilter {
        project_id: input.project.clone(),
        release_id: input.release.clone(),
        include_deleted: true,
        ..Default::default()
    };
    let mut questions: Vec<QuestionView> = board::list_tickets(board, &filter)
        .into_iter()
        .flat_map(|ticket| {
            ticket
                .comments
                .iter()
                .filter(|c| c.question.is_some())
                .map(move |comment| {
                    let answer = reply(ticket, comment);
                    let state = if comment.recorded_by.is_some() {
                        "recorded"
                    } else {
                        answer
                            .and_then(|c| c.answer.as_ref())
                            .map_or("open", |answer| answer.outcome.state())
                    };
                    QuestionView {
                        comment: comment.clone(),
                        state: state.into(),
                        answer: answer.cloned(),
                    }
                })
        })
        .collect();
    questions.sort_by(|a, b| {
        b.comment
            .created_at
            .cmp(&a.comment.created_at)
            .then_with(|| b.comment.id.cmp(&a.comment.id))
    });
    let start = match &input.cursor {
        Some(cursor) => {
            questions
                .iter()
                .position(|row| &row.comment.id == cursor)
                .ok_or("invalid question cursor")?
                + 1
        }
        None => 0,
    };
    let mut rows: Vec<_> = questions
        .into_iter()
        .skip(start)
        .filter(|row| input.state.as_ref().is_none_or(|state| state == &row.state))
        .collect();
    let limit = input.limit.unwrap_or(100).clamp(1, 500);
    let more = rows.len() > limit;
    rows.truncate(limit);
    Ok(QuestionList {
        cursor: more.then(|| rows.last().expect("positive limit").comment.id.clone()),
        count: rows.len(),
        questions: rows,
    })
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct AnswerInput {
    pub ticket_id: String,
    pub comment_id: String,
    /// Structured harness answers: header and choice, choices, other or skipped.
    #[serde(default)]
    pub answers: Option<Vec<StructuredAnswer>>,
    #[serde(default)]
    pub dismissed: bool,
    pub user: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct StructuredAnswer {
    pub header: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choices: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<bool>,
}

pub fn answer_request(board: &Board, input: &AnswerInput) -> Result<Value, String> {
    let ticket = board::find_ticket(board, &input.ticket_id)
        .ok_or_else(|| format!("ticket not found: {}", input.ticket_id))?;
    answer_request_on(ticket, input)
}

fn answer_request_on(ticket: &Ticket, input: &AnswerInput) -> Result<Value, String> {
    if input.user.trim().is_empty()
        || input.dismissed == input.answers.is_some()
        || input.answers.as_ref().is_some_and(Vec::is_empty)
    {
        return Err("user and exactly one of answers or dismissed are required".into());
    }
    let comment = ticket
        .comments
        .iter()
        .find(|c| c.id == input.comment_id)
        .ok_or("question comment not found on this ticket")?;
    let question = comment
        .question
        .as_ref()
        .ok_or("comment is not a question")?;
    if comment.recorded_by.is_some() {
        return Err("a recorded choice is not a harness question".into());
    }
    let mut request = json!({"session_id":question.session_id,"question_id":question.question_id,"by":{"channel":"kanban","user":input.user}});
    if input.dismissed {
        request["dismissed"] = json!(true);
    } else {
        request["answers"] = json!(input.answers);
    }
    Ok(request)
}

async fn call(ctx: &Ctx, function_id: &str, payload: Value) -> Result<Value, Error> {
    ctx.iii
        .call(CallRequest {
            function_id: function_id.into(),
            payload,
            action: None,
            timeout_ms: Some(10_000),
        })
        .await
}

/// Persist a complete pair atomically, then announce each new comment in order.
async fn persist(
    ctx: &Ctx,
    run: impl FnOnce(&mut Board, &str) -> Result<Vec<CommentResult>, String>,
) -> Result<Vec<Comment>, Error> {
    let (comments, deliveries) = ctx
        .store
        .update(|board, config| {
            let at = board::next_at(board, chrono::Utc::now().timestamp_millis());
            let added = run(board, &at)?;
            let deliveries: Vec<_> = added
                .iter()
                .map(|result| {
                    let view = board::ticket_view(
                        board,
                        &result.ticket,
                        &config.done_status,
                        config.canceled_status.as_deref(),
                    );
                    let changes = functions::change_events(
                        board,
                        "comment.created",
                        std::slice::from_ref(&view),
                        Some(&result.comment),
                        &at,
                    );
                    let comment = CommentEvent {
                        event: "comment.created".into(),
                        ticket_id: view.ticket.id.clone(),
                        ticket_key: view.ticket.key.clone(),
                        ticket: view.into(),
                        comment: result.comment.clone(),
                        author: result.comment.author.clone(),
                        at: at.clone(),
                    };
                    (changes, comment)
                })
                .collect();
            Ok((
                added.into_iter().map(|result| result.comment).collect(),
                deliveries,
            ))
        })
        .await
        .map_err(Error::Handler)?;
    for (changes, comment) in deliveries {
        for change in changes {
            events::emit_change(&ctx.iii, &change).await;
        }
        events::emit_comment(&ctx.iii, &comment).await;
    }
    Ok(comments)
}

/// Whether the question of `entry` is on the board already.
fn mirrored(board: &Board, entry: &AskEntry) -> bool {
    board.tickets.values().any(|ticket| {
        ticket.comments.iter().any(|comment| {
            comment.recorded_by.is_none()
                && comment.question.as_ref().is_some_and(|question| {
                    question.session_id == entry.question.session_id
                        && question.question_id == entry.question.question_id
                })
        })
    })
}

fn names_ticket(entry: &AskEntry) -> bool {
    entry
        .question
        .about
        .as_ref()
        .is_some_and(|about| about.ticket.is_some())
}

/// The card the asking session is linked to, as its metadata says.
async fn session_ticket(ctx: &Ctx, entry: &AskEntry) -> Result<Option<String>, Error> {
    let session = call(
        ctx,
        "session::get",
        json!({"session_id":entry.question.session_id}),
    )
    .await?;
    Ok(session["meta"]["metadata"]["kanban_ticket"]
        .as_str()
        .map(String::from))
}

/// Mirror one harness entry onto its card. `asked_now` says the question was
/// asked just now, so on a team board it may open a new one there.
async fn mirror_entry(ctx: &Ctx, entry: AskEntry, asked_now: bool) -> Result<(), Error> {
    if let Some(link) = ctx.remote.link() {
        return mirror_on_team(ctx, &link, vec![entry], asked_now).await;
    }
    let board = ctx.store.read().await.map_err(Error::Handler)?;
    let session_ticket = if !mirrored(&board, &entry) && !names_ticket(&entry) {
        session_ticket(ctx, &entry).await?
    } else {
        None
    };
    persist(ctx, |board, at| {
        mirror(board, &entry, session_ticket.as_deref(), at)
    })
    .await?;
    Ok(())
}

/// One harness entry of a client, for its server.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct MirrorEntry {
    pub entry: AskEntry,
    /// The card the asking session is linked to, for a question that names none.
    #[serde(default)]
    pub session_ticket: Option<String>,
    /// Put a question the board does not have on its card. False only settles
    /// one that is there.
    #[serde(default)]
    pub open: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MirrorInput {
    pub entries: Vec<MirrorEntry>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Mirrored {
    /// Comments written: a question and its answer count one each.
    pub added: u64,
}

/// What [`MIRROR_FN`] does to the board.
pub fn mirror_all(
    board: &mut Board,
    entries: &[MirrorEntry],
    at: &str,
) -> Result<Vec<CommentResult>, String> {
    let mut added = Vec::new();
    for row in entries {
        if row.open || mirrored(board, &row.entry) {
            added.extend(mirror(
                board,
                &row.entry,
                row.session_ticket.as_deref(),
                at,
            )?);
        }
    }
    Ok(added)
}

/// `kanban::question::mirror`, on the server.
pub async fn mirror_entries(ctx: Arc<Ctx>, input: MirrorInput) -> Result<Mirrored, Error> {
    let added = persist(&ctx, |board, at| mirror_all(board, &input.entries, at)).await?;
    Ok(Mirrored {
        added: added.len() as u64,
    })
}

/// Send this machine's harness entries to the team board. The harness also
/// holds the questions asked while this machine worked on its local board, and
/// `KAN-7` is another card there: only a question asked since the team board
/// was set opens a new one, any older one is at most settled.
async fn mirror_on_team(
    ctx: &Ctx,
    link: &Link,
    entries: Vec<AskEntry>,
    asked_now: bool,
) -> Result<(), Error> {
    let mut rows = Vec::with_capacity(entries.len());
    for mut entry in entries {
        let open = asked_now || entry.question.asked_at >= link.since();
        let session_ticket = if open && !names_ticket(&entry) {
            session_ticket(ctx, &entry).await?
        } else {
            None
        };
        entry.question.asked_on = Some(link.user().to_string());
        rows.push(MirrorEntry {
            entry,
            session_ticket,
            open,
        });
    }
    if rows.is_empty() {
        return Ok(());
    }
    link.forward(MIRROR_FN, json!({ "entries": rows })).await?;
    Ok(())
}

/// Boot reconciliation, retried while the harness is unavailable. Paging includes
/// closed entries so missed settlements also repair the append-only log.
pub async fn reconcile(ctx: &Ctx) -> Result<(), Error> {
    let mut cursor = None;
    loop {
        let value = call(
            ctx,
            "harness::ask::list",
            json!({"limit":100,"cursor":cursor}),
        )
        .await?;
        let page: AskPage = serde_json::from_value(value)
            .map_err(|e| Error::Handler(format!("harness ask list: {e}")))?;
        match ctx.remote.link() {
            Some(link) => mirror_on_team(ctx, &link, page.entries, false).await?,
            None => {
                for entry in page.entries {
                    mirror_entry(ctx, entry, false).await?;
                }
            }
        }
        match page.cursor {
            Some(next) if cursor.as_ref() != Some(&next) => cursor = Some(next),
            None => return Ok(()),
            Some(_) => {
                return Err(Error::Handler(
                    "harness ask list repeated its cursor".into(),
                ));
            }
        }
    }
}

pub fn register(ctx: &Arc<Ctx>) {
    for (source, target) in [
        (ON_ASK_SOURCE, ON_ASK),
        ("harness::on-ask-settled", ON_SETTLED),
    ] {
        let handler_ctx = ctx.clone();
        ctx.iii.register_function(
            target,
            RegisterFunction::new_async(move |delivery: Delivery| {
                let ctx = handler_ctx.clone();
                async move {
                    mirror_entry(&ctx, delivery.input, source == ON_ASK_SOURCE).await?;
                    Ok::<_, Error>(crate::dispatch::Ack { ok: true })
                }
            })
            .description("Internal: mirror a harness question or settlement onto its card.")
            .metadata(json!({"internal":true})),
        );
        // The SDK retains the observer while the source worker is unavailable.
        ctx.iii
            .observe(Source::function(source).capture([Capture::Input]), target);
    }
}

pub fn spawn_reconcile(ctx: Arc<Ctx>) {
    tokio::spawn(async move { reconcile_until_done(&ctx).await });
}

pub async fn reconcile_until_done(ctx: &Ctx) {
    while let Err(error) = reconcile(ctx).await {
        tracing::warn!(%error, "kanban question reconciliation failed; will retry");
        tokio::time::sleep(RECONCILE_RETRY).await;
    }
}

/// What `kanban::question::answer` returns: the harness's closed ask entry, or
/// `{outcome}` when the ask was gone and the answer was kept on the board.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AnswerResult {
    #[serde(flatten)]
    pub fields: serde_json::Map<String, Value>,
}

impl From<Value> for AnswerResult {
    fn from(value: Value) -> Self {
        let fields = match value {
            Value::Object(map) => map,
            other => serde_json::Map::from_iter([("value".to_string(), other)]),
        };
        Self { fields }
    }
}

/// The answer as one text, for a card whose question the harness no longer has.
fn answer_text(answers: Option<&Vec<StructuredAnswer>>) -> String {
    let Some(answers) = answers else {
        return "Let the agent decide.".into();
    };
    answers
        .iter()
        .map(|answer| {
            let mut values = answer.choice.iter().cloned().collect::<Vec<_>>();
            values.extend(answer.choices.iter().flatten().cloned());
            values.extend(
                answer
                    .other
                    .as_deref()
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .map(String::from),
            );
            format!(
                "{}: {}",
                answer.header,
                if answer.skipped == Some(true) {
                    "(skipped)".into()
                } else {
                    values.join(", ")
                }
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The ticket, from the board this worker works on.
async fn ticket_of(ctx: &Ctx, link: Option<&Link>, id: &str) -> Result<Ticket, Error> {
    match link {
        Some(link) => {
            let ticket = link
                .forward("kanban::ticket::get", json!({ "id": id }))
                .await?;
            serde_json::from_value(ticket).map_err(|error| Error::Serde(error.to_string()))
        }
        None => {
            let board = ctx.store.read().await.map_err(Error::Handler)?;
            board::find_ticket(&board, id)
                .cloned()
                .ok_or_else(|| Error::Handler(format!("ticket not found: {id}")))
        }
    }
}

/// Only the harness of the machine that asked holds a question. Another one
/// says it is gone, and the card would be closed with the agent still waiting.
pub fn asked_here(asked_on: Option<&str>, me: Option<&str>) -> Result<(), Error> {
    if asked_on == me {
        return Ok(());
    }
    let place = match asked_on {
        Some(person) => format!("{person}'s machine"),
        None => "the server of the team board".into(),
    };
    Err(Error::Remote {
        code: ASKED_ELSEWHERE.into(),
        message: format!("the agent that asked this runs on {place}; it is answered there"),
        stacktrace: None,
    })
}

pub async fn answer(ctx: Arc<Ctx>, input: AnswerInput) -> Result<AnswerResult, Error> {
    let link = ctx.remote.link();
    let link = link.as_deref();
    let ticket = ticket_of(&ctx, link, &input.ticket_id).await?;
    let request = answer_request_on(&ticket, &input).map_err(Error::Handler)?;
    let question = ticket
        .comments
        .into_iter()
        .find(|comment| comment.id == input.comment_id)
        .and_then(|comment| comment.question)
        .expect("the request was built from this question");
    asked_here(question.asked_on.as_deref(), link.map(Link::user))?;
    // The harness reserves and closes the ask. Its event normally writes the reply.
    match call(&ctx, "harness::ask::answer", request).await {
        Ok(answer) => Ok(answer.into()),
        Err(error) if matches!(&error, Error::Remote { message, .. } if message.contains("harness/invalid_request: ask entry not found")) =>
        {
            let entry = MirrorEntry {
                entry: AskEntry {
                    question,
                    asked_by: None,
                    state: AskState::Answered,
                    answer_text: Some(answer_text(input.answers.as_ref())),
                    by: Some(AnswerBy {
                        channel: "kanban".into(),
                        user: Some(input.user),
                    }),
                    outcome: Some(AnswerOutcome::NotDelivered),
                    settled_at: None,
                },
                session_ticket: None,
                open: false,
            };
            match link {
                Some(link) => {
                    link.forward(MIRROR_FN, json!({ "entries": [entry] }))
                        .await?;
                }
                None => {
                    persist(&ctx, |board, at| mirror_all(board, &[entry], at)).await?;
                }
            }
            // An answer that was there already is kept: say which one it is.
            let ticket = ticket_of(&ctx, link, &input.ticket_id).await?;
            let outcome = ticket
                .comments
                .iter()
                .find(|comment| comment.id == input.comment_id)
                .and_then(|comment| reply(&ticket, comment))
                .and_then(|comment| comment.answer.as_ref())
                .map(|answer| answer.outcome)
                .ok_or_else(|| Error::Handler("question answer reply was not persisted".into()))?;
            Ok(json!({"outcome":outcome}).into())
        }
        Err(error) => Err(error),
    }
}

pub async fn record_question(ctx: Arc<Ctx>, input: RecordInput) -> Result<QuestionView, Error> {
    let comments = persist(&ctx, |board, at| record(board, input, at)).await?;
    Ok(QuestionView {
        comment: comments[0].clone(),
        state: "recorded".into(),
        answer: Some(comments[1].clone()),
    })
}

pub async fn list_questions(ctx: Arc<Ctx>, input: ListInput) -> Result<QuestionList, Error> {
    list(&ctx.store.read().await.map_err(Error::Handler)?, &input).map_err(Error::Handler)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: the board offering a free-text field for a question whose
    // answer the harness then refuses, so the card cannot be sent.
    #[test]
    fn a_question_keeps_whether_it_takes_free_text() {
        let fixed: AskQuestion = serde_json::from_value(json!({"header": "TLS",
            "question": "Use TLS?", "free_text": false,
            "options": [{"label": "Yes"}, {"label": "No"}]}))
        .unwrap();
        assert_eq!(serde_json::to_value(&fixed).unwrap()["free_text"], false);
        let open: AskQuestion =
            serde_json::from_value(json!({"header": "DB", "question": "Which?", "options": []}))
                .unwrap();
        assert!(
            serde_json::to_value(&open)
                .unwrap()
                .get("free_text")
                .is_none()
        );
    }
}
