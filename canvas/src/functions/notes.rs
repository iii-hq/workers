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
use crate::folder::notes::words;
use crate::folder::once::Request;
use crate::folder::{Canvas, Event};
use crate::worker::Worker;

/// How long `canvas::notes::wait` waits at most.
const LONGEST: u64 = 60 * 60 * 1_000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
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
    /// Up to 64 letters of the caller's own, new for each note. The same one
    /// within a day gets the first answer again, and writes nothing; with
    /// another note it is refused.
    #[serde(default)]
    pub request_id: Option<String>,
}

const ADD: &str = "canvas::notes::add";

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
    let request = Request::of(ask.request_id, &note)?;
    let keep = move |canvas: &mut Canvas| {
        let request = request.as_ref();
        if let Some(mut known) = canvas.answered::<NoteResponse>(ADD, request)? {
            known.note.words = words(&note.words, "a note")?;
            return Ok(known);
        }
        let note = canvas.add_note(note)?;
        let answer = draft(canvas, &note.id)?;
        // Many are remembered. Its words come with the request again.
        let mut short = answer.clone();
        short.note.words.clear();
        canvas.remember(ADD, request, &short);
        Ok(answer)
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
    let notes = worker.look(&ask.canvas_id, look).await?;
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
    /// Up to 64 letters of the caller's own, new for each batch. The same one
    /// within a day gets the first answer again, and sends nothing; for
    /// another `round` it is refused.
    #[serde(default)]
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SendResponse {
    pub round: u32,
    /// Notes in it.
    pub count: usize,
    /// There was nothing to send, and this is the batch that went a moment
    /// ago: the button was pressed twice.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub nothing_new: bool,
    /// The agent is still drawing the round before: this one is next.
    pub next: bool,
    /// A conversation hears of them.
    pub reaches: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

/// How a batch stands with who is to hear of it.
fn sent(canvas: &Canvas, (round, count): (u32, usize), nothing_new: bool) -> SendResponse {
    let agent = canvas.file.agent.as_ref();
    let reaches = agent.is_some_and(|agent| agent.observer_id.is_some());
    let why_not = match agent {
        _ if reaches => None,
        None => Some("no agent has this canvas: give it to one"),
        Some(_) => Some("nothing tells its agent of notes: give it to another one"),
    };
    let drawing = canvas.drawing();
    SendResponse {
        round,
        count,
        nothing_new,
        next: drawing.is_some_and(|drawing| drawing.n != round),
        reaches,
        why_not: why_not.map(str::to_string),
    }
}

async fn send(worker: Arc<Worker>, ask: SendRequest) -> Res<SendResponse> {
    let request = Request::of(ask.request_id, &ask.round)?;
    let send = move |canvas: &mut Canvas| {
        let request = request.as_ref();
        canvas.once("canvas::notes::send", request, |canvas| {
            let request = request.map(|request| request.id.as_str());
            if let Some(known) = request.and_then(|request| canvas.sent_by(request)) {
                return Ok(sent(canvas, known, false));
            }
            if canvas.file.notes.is_empty()
                && ask.round.is_none()
                && let Some(known) = canvas.just_sent()
            {
                return Ok(sent(canvas, known, true));
            }
            let now = canvas.send_notes(ask.round, request)?;
            Ok(sent(canvas, now, false))
        })
    };
    worker.on(&ask.canvas_id, send).await
}

// ---- answer ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerRequest {
    pub canvas_id: String,
    pub answers: Vec<Answer>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub note: String,
    /// What you did about it, in one plain line: "The total stays in view now".
    #[serde(default)]
    pub text: Option<String>,
    /// What you need to know, alone or beside `text`: the note then waits for
    /// the person.
    #[serde(default)]
    pub question: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AnswerResponse {
    /// Notes of the round that still have no answer.
    pub left: Vec<String>,
    /// What to do now that none is left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

async fn answer(worker: Arc<Worker>, ask: AnswerRequest) -> Res<AnswerResponse> {
    let session = Caller::now().session();
    if ask.answers.is_empty() {
        return Err(bad("give in `answers` at least one"));
    }
    let answer = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        for one in &ask.answers {
            canvas.answer(&one.note, one.text.as_deref(), one.question.as_deref())?;
        }
        let left = canvas.drawing().map(Round::unanswered).unwrap_or_default();
        let ends = left.is_empty() && canvas.drawing().is_some();
        Ok(AnswerResponse {
            next: ends.then(|| {
                "Every note has an answer. End the round: canvas::rounds::finish, with a `title` and a `summary`."
                    .to_string()
            }),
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
        let now = worker.look(&ask.canvas_id, look).await?;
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
        "The notes the person sent, each with its screen, what is under its point and a picture of the place, a file to \
         open. Reading them begins their round: draw, answer each one, then canvas::rounds::finish.",
        super::taking::read,
    );
    book.function(
        "canvas::notes::answer",
        "Answer the notes",
        "Tells the person what you did about each note, in one plain line, asks what you need to know, or both.",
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
