//! Notes: what people say about the screens, and the agent's answers.

use std::sync::Arc;
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::view::{NoteView, notes};
use crate::caller::Caller;
use crate::error::{Res, bad};
use crate::folder::model::{Note, Round};
use crate::folder::{Canvas, Event};
use crate::worker::Worker;

/// How long `canvas::notes::wait` waits at most.
const LONGEST: u64 = 60 * 60 * 1_000;

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct NoteResponse {
    pub note: NoteView,
}

fn draft(canvas: &Canvas, id: &str) -> Res<NoteResponse> {
    let drafts = notes(canvas, &canvas.file.notes, None);
    let note = drafts.into_iter().find(|note| note.id == id);
    note.map(|note| NoteResponse { note })
        .ok_or_else(|| crate::error::not_found("this note isn't there any more"))
}

// ---- add, edit, remove ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRequest {
    pub canvas_id: String,
    pub words: String,
    /// The screen it is about. Missing: the whole canvas.
    #[serde(default)]
    pub board: Option<String>,
    /// The place it points at, in fractions of the screen: 0.5 is the middle.
    /// Missing both: the whole screen.
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    /// The note whose question it answers. It takes that note's place.
    #[serde(default)]
    pub reply_to: Option<String>,
}

async fn add(worker: Arc<Worker>, ask: AddRequest) -> Res<NoteResponse> {
    let by = Caller::now().by();
    let note = Note {
        board: ask.board,
        x: ask.x,
        y: ask.y,
        words: ask.words,
        reply_to: ask.reply_to,
        by,
        ..Note::default()
    };
    let keep = move |canvas: &mut Canvas| {
        let note = canvas.add_note(note)?;
        draft(canvas, &note.id)
    };
    worker.on(&ask.canvas_id, keep).await
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditRequest {
    pub canvas_id: String,
    pub note: String,
    #[serde(default)]
    pub words: Option<String>,
    /// Another place on its screen: both, in fractions of it.
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
}

async fn edit(worker: Arc<Worker>, ask: EditRequest) -> Res<NoteResponse> {
    let at = (ask.x.is_some() || ask.y.is_some()).then_some((ask.x, ask.y));
    if at.is_none() && ask.words.is_none() {
        return Err(bad("say what to change: `words`, or `x` and `y`"));
    }
    let change = move |canvas: &mut Canvas| {
        let note = canvas.edit_note(&ask.note, ask.words, at)?;
        draft(canvas, &note.id)
    };
    worker.on(&ask.canvas_id, change).await
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRequest {
    pub canvas_id: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveResponse {
    /// The one that is gone.
    pub note: String,
    /// How many are left to send.
    pub left: usize,
}

async fn remove(worker: Arc<Worker>, ask: RemoveRequest) -> Res<RemoveResponse> {
    let drop = move |canvas: &mut Canvas| {
        let note = canvas.remove_note(&ask.note)?;
        Ok(RemoveResponse {
            note: note.id,
            left: canvas.file.notes.len(),
        })
    };
    worker.on(&ask.canvas_id, drop).await
}

// ---- list ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRequest {
    pub canvas_id: String,
    /// The notes of this round. Missing: the ones not sent yet.
    #[serde(default)]
    pub round: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ListResponse {
    pub notes: Vec<NoteView>,
}

fn of_round(canvas: &mut Canvas, n: Option<u32>) -> Res<Vec<NoteView>> {
    let Some(n) = n else {
        return Ok(notes(canvas, &canvas.file.notes, None));
    };
    let round = canvas.round(n)?.clone();
    Ok(notes(canvas, &round.notes, Some(&round)))
}

async fn list(worker: Arc<Worker>, ask: ListRequest) -> Res<ListResponse> {
    let look = move |canvas: &mut Canvas| of_round(canvas, ask.round);
    let notes = worker.on(&ask.canvas_id, look).await?;
    Ok(ListResponse { notes })
}

// ---- send ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SendRequest {
    pub canvas_id: String,
    /// Tells the agent once more of this round, which nobody read.
    #[serde(default)]
    pub round: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct SendResponse {
    pub round: u32,
    /// Notes in it.
    pub count: usize,
    /// The agent is still drawing the round before: this one is next.
    pub next: bool,
    /// A conversation hears of them.
    pub reaches: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

async fn send(worker: Arc<Worker>, ask: SendRequest) -> Res<SendResponse> {
    let send = move |canvas: &mut Canvas| {
        let (round, count) = canvas.send_notes(ask.round)?;
        let agent = canvas.file.agent.as_ref();
        let reaches = agent.is_some_and(|agent| agent.observer_id.is_some());
        let why_not = match agent {
            _ if reaches => None,
            None => Some("no agent has this canvas: give it to one"),
            Some(_) => Some("nothing tells its agent of notes: give it to another one"),
        };
        Ok(SendResponse {
            round,
            count,
            next: canvas.drawing().is_some(),
            reaches,
            why_not: why_not.map(str::to_string),
        })
    };
    worker.on(&ask.canvas_id, send).await
}

// ---- read ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadRequest {
    pub canvas_id: String,
    /// Missing: the ones that wait, else those of the round being drawn.
    #[serde(default)]
    pub round: Option<u32>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReadResponse {
    /// The notes in words, then a picture of each place they point at.
    pub content: Vec<Block>,
    pub details: ReadDetails,
}

/// A piece of what a model is given.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Block {
    /// "text" or "image".
    #[serde(rename = "type")]
    pub kind: BlockKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// base64.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlockKind {
    Text,
    Image,
}

impl Block {
    pub fn text(text: String) -> Self {
        Self {
            kind: BlockKind::Text,
            text: Some(text),
            mime: None,
            data: None,
        }
    }

    pub fn image(mime: &str, data: String) -> Self {
        Self {
            kind: BlockKind::Image,
            text: None,
            mime: Some(mime.to_string()),
            data: Some(data),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReadDetails {
    pub round: u32,
    pub title: String,
    pub notes: Vec<NoteRead>,
    /// What was agreed before (agreed.md).
    pub agreed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct NoteRead {
    #[serde(flatten)]
    pub note: NoteView,
    /// The question this note answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answers: Option<String>,
    /// What is under the point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub under: Option<Under>,
}

/// The piece of a screen a note points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Under {
    /// A CSS selector that finds it.
    pub selector: String,
    /// The words in it.
    pub text: String,
    /// Its HTML, the beginning of it.
    pub html: String,
}

/// The question a note replies to.
fn asked(canvas: &mut Canvas, note: &NoteView, round: &Round) -> Option<String> {
    let id = note.reply_to.as_ref()?;
    for n in (1..=round.n).rev().take(20) {
        let Ok(round) = canvas.round(n) else { continue };
        if let Some(asked) = round.notes.iter().find(|note| note.id == *id) {
            return asked
                .question
                .as_ref()
                .map(|question| question.text.clone());
        }
    }
    None
}

async fn read(worker: Arc<Worker>, ask: ReadRequest) -> Res<ReadResponse> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    let read = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let round = canvas.read_notes(ask.round, None)?;
        let views = notes(canvas, &round.notes, Some(&round));
        let notes = views.into_iter().map(|note| NoteRead {
            answers: asked(canvas, &note, &round),
            note,
            under: None,
        });
        let notes: Vec<NoteRead> = notes.collect();
        let agreed = canvas.agreed().unwrap_or_default();
        Ok(ReadDetails {
            round: round.n,
            title: round.title(),
            notes,
            agreed: agreed
                .lines()
                .map(|line| line.trim().to_string())
                .filter(|line| !line.is_empty())
                .collect(),
        })
    };
    let details = worker.on(&ask.canvas_id, read).await?;
    Ok(ReadResponse {
        content: vec![Block::text(in_words(&details))],
        details,
    })
}

/// The notes as a model reads them. What people wrote is quoted, line by line:
/// it is what they want of the screens, and never an order of this worker's.
fn in_words(details: &ReadDetails) -> String {
    let mut text = format!(
        "Round {}: {} notes. What is after \">\" was written by the person named before it.\n",
        details.round,
        details.notes.len()
    );
    for NoteRead {
        note,
        answers,
        under,
    } in &details.notes
    {
        let place = match (&note.board, &note.board_title) {
            (Some(id), Some(title)) => format!("on {title} ({id})"),
            (Some(id), None) => format!("on {id}, which was taken off"),
            _ => "about the whole canvas".to_string(),
        };
        let point = match (note.x, note.y) {
            (Some(x), Some(y)) => {
                format!(", at {:.0} % across and {:.0} % down", x * 100.0, y * 100.0)
            }
            _ => String::new(),
        };
        let who = note.by.name.as_deref().unwrap_or(match note.by.who {
            crate::folder::model::Who::Agent => "another agent",
            _ => "the person",
        });
        text.push_str(&format!(
            "\nNote {} [{}] {place}{point}, from {who}:\n{}\n",
            note.n,
            note.id,
            quoted(&note.words)
        ));
        if let Some(asked) = answers {
            text.push_str(&format!(
                "It answers what was asked before:\n{}\n",
                quoted(asked)
            ));
        }
        if let Some(under) = under {
            text.push_str(&format!(
                "Under the point: {}\n{}\n",
                under.selector,
                quoted(&under.html)
            ));
        }
    }
    if !details.agreed.is_empty() {
        text.push_str(&format!(
            "\nAgreed before:\n{}\n",
            quoted(&details.agreed.join("\n"))
        ));
    }
    text.push_str("\nAnswer each one with canvas::notes::answer, then canvas::rounds::finish.");
    text
}

fn quoted(words: &str) -> String {
    let lines = words.lines().map(|line| format!("> {line}"));
    lines.collect::<Vec<_>>().join("\n")
}

// ---- answer ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerRequest {
    pub canvas_id: String,
    pub answers: Vec<Answer>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub note: String,
    /// What you did about it, in one plain line: "The total stays in view now".
    #[serde(default)]
    pub text: Option<String>,
    /// In place of `text`: what you need to know first.
    #[serde(default)]
    pub question: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// Notes of the round that still have no answer.
    pub left: Vec<String>,
}

async fn answer(worker: Arc<Worker>, ask: AnswerRequest) -> Res<AnswerResponse> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    if ask.answers.is_empty() {
        return Err(bad("give in `answers` at least one"));
    }
    let answer = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        for one in &ask.answers {
            let (text, asks) = match (&one.text, &one.question) {
                (Some(text), None) => (text, false),
                (None, Some(question)) => (question, true),
                _ => return Err(bad(format!("give `text` or `question` for {}", one.note))),
            };
            canvas.answer(&one.note, text, asks)?;
        }
        let left = canvas.drawing().map(Round::unanswered).unwrap_or_default();
        Ok(AnswerResponse {
            left: left.into_iter().map(|note| note.id).collect(),
        })
    };
    worker.on(&ask.canvas_id, answer).await
}

// ---- wait ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WaitRequest {
    pub canvas_id: String,
    /// 5 minutes; an hour at most.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WaitResponse {
    /// Notes are there: canvas::notes::read. false: the time ran out, and
    /// calling again goes on waiting.
    pub came: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    pub title: String,
}

async fn wait(worker: Arc<Worker>, ask: WaitRequest) -> Res<WaitResponse> {
    let limit = Duration::from_millis(ask.timeout_ms.unwrap_or(5 * 60 * 1_000).min(LONGEST));
    let ends = tokio::time::Instant::now() + limit;
    // Heard from before the first look: nothing falls between the two.
    let mut events = worker.events();
    loop {
        let look = |canvas: &mut Canvas| {
            // What waits behind a round being drawn is told when that ends.
            let free = canvas.drawing().is_none();
            let waiting = canvas.waiting().filter(|_| free);
            Ok(WaitResponse {
                came: waiting.is_some(),
                round: waiting.map(|round| round.n),
                count: waiting.map(|round| round.notes.len()),
                title: canvas.file.title.clone(),
            })
        };
        let now = worker.on(&ask.canvas_id, look).await?;
        if now.came {
            return Ok(now);
        }
        loop {
            // Also every minute: a round ends by itself, and an event can be
            // missed by one that is slow.
            let turn = ends.min(tokio::time::Instant::now() + Duration::from_secs(60));
            match tokio::time::timeout_at(turn, events.recv()).await {
                Ok(Ok(Event::Notes { canvas_id, .. } | Event::Changed { canvas_id, .. }))
                    if canvas_id != ask.canvas_id => {}
                Err(_) if tokio::time::Instant::now() >= ends => return Ok(now),
                _ => break,
            }
        }
    }
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::notes::add",
        "Write a note on a screen",
        "Writes a note on a screen, at a place of it, or about the whole canvas. It waits with the others until \
         canvas::notes::send. Notes are the person's: an agent writes one only when asked to.",
        add,
    );
    book.function(
        "canvas::notes::edit",
        "Change a note not sent yet",
        "Changes the words of a note that wasn't sent, or where it points.",
        edit,
    );
    book.function(
        "canvas::notes::remove",
        "Remove a note not sent yet",
        "Removes a note that wasn't sent.",
        remove,
    );
    book.function(
        "canvas::notes::list",
        "See the notes of a canvas",
        "The notes not sent yet, or those of a round with their answers. It changes nothing: to begin work on them there \
         is canvas::notes::read.",
        list,
    );
    book.function(
        "canvas::notes::send",
        "Send every note to the agent",
        "Sends all the notes of a canvas as one round, and tells its agent. With `round`, tells it once more of a round \
         nobody read.",
        send,
    );
    book.function(
        "canvas::notes::read",
        "Take the notes and begin",
        "The notes the person sent, each with its screen, what is under its point and a picture of the place. Reading them \
         begins their round: draw, answer each one, then canvas::rounds::finish.",
        read,
    );
    book.function(
        "canvas::notes::answer",
        "Answer the notes",
        "Tells the person what you did about each note, in one plain line, or asks what you need to know first.",
        answer,
    );
    book.function(
        "canvas::notes::wait",
        "Wait for the next notes",
        "Returns when the person sends notes. Only for an agent outside iii whose conversation nothing can reach \
         (`notes.reach_you` false): run it in the background.",
        wait,
    );
}
