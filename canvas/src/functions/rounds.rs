//! Rounds: what was asked, what was drawn for it, and going back.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::view::{self, NoteView, PictureRef, RoundHead, notes, round_head};
use crate::caller::Caller;
use crate::error::{Res, codes, refuse};
use crate::folder::model::{Board, ChangeKind, Note, Round, Scene};
use crate::folder::rounds::{Finish, place};
use crate::folder::{Canvas, line};
use crate::worker::Worker;
use crate::zone::{Clock, viewer};

// ---- start ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartRequest {
    pub canvas_id: String,
    /// What the person asked for, in their words.
    pub about: String,
    /// Two or three words for it: "A tip step". Missing: the beginning of `about`.
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StartResponse {
    pub round: u32,
    pub title: String,
}

fn title_from(title: Option<String>) -> Res<Option<String>> {
    let title = title
        .map(|title| line(&title, 60, "the title"))
        .transpose()?;
    Ok(title.filter(|title| !title.is_empty()))
}

async fn start(worker: Arc<Worker>, ask: StartRequest) -> Res<StartResponse> {
    let caller = Caller::now();
    let session = caller.session();
    let title = title_from(ask.title)?;
    let begin = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let round = canvas.start_round(&ask.about, title, None)?;
        Ok(StartResponse {
            round,
            title: canvas.round(round)?.title(),
        })
    };
    worker.on(&ask.canvas_id, begin).await
}

// ---- finish ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishRequest {
    pub canvas_id: String,
    /// Two or three words for the round, as in canvas::rounds::start. Missing:
    /// it keeps the one it has.
    #[serde(default)]
    pub title: Option<String>,
    /// One or two plain sentences for the person: what is different now.
    #[serde(default)]
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FinishResponse {
    pub round: u32,
    pub title: String,
    /// It had ended already: this is that round again, and nothing was done.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub already: bool,
    pub changed: Vec<Changed>,
    /// Notes that got no answer: the person sees "Not answered".
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unanswered: Vec<NoteBrief>,
    /// Screens you planned and didn't draw. They stay as outlines: draw them,
    /// or take them off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_drawn: Vec<String>,
    /// Screens of this round nobody looked at as they are now: canvas::look at
    /// them before you tell the person that it is done.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_looked_at: Vec<String>,
    /// Notes came while you were drawing: canvas::notes::read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Changed {
    pub board: String,
    pub title: String,
    pub what: ChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoteBrief {
    pub note: String,
    pub words: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Next {
    pub round: u32,
    pub notes: usize,
}

fn brief(notes: &[Note]) -> Vec<NoteBrief> {
    let brief = notes.iter().map(|note| NoteBrief {
        note: note.id.clone(),
        words: note.words.chars().take(120).collect(),
    });
    brief.collect()
}

fn changed(round: &Round) -> Vec<Changed> {
    let empty = Scene::default();
    let scenes = [&round.after, &round.before].map(|scene| scene.as_ref().unwrap_or(&empty));
    let title = |id: &str| {
        let mut shown = scenes.iter().flat_map(|scene| &scene.boards);
        let found = shown.find(|shown| shown.id == id);
        found.map_or_else(|| id.to_string(), |shown| shown.title.clone())
    };
    let changed = round.changed.iter().map(|change| Changed {
        board: change.board.clone(),
        title: title(&change.board),
        what: change.what,
    });
    changed.collect()
}

async fn finish(worker: Arc<Worker>, ask: FinishRequest) -> Res<FinishResponse> {
    let session = Caller::now().session();
    let summary = ask
        .summary
        .map(|summary| line(&summary, 1_000, "the summary"))
        .transpose()?;
    let summary = summary.filter(|summary| !summary.is_empty());
    let title = title_from(ask.title)?;
    // Without a browser there is nothing to look at.
    let can_look = worker.pictures.trouble().is_none();
    let end = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let (round, already) = match canvas.finish(title, summary)? {
            Finish::Closed(round) => (round, false),
            Finish::Already(round) => (round, true),
            // Said outside: a refusal here would forget that it was said.
            Finish::Unanswered(n, open) => return Ok(Err((n, brief(&open)))),
        };
        let undrawn = round.plan.iter().filter(|id| {
            let board = canvas.board(id);
            board.is_ok_and(|board| board.version.is_none())
        });
        let drawn = round.changed.iter().filter(|change| {
            let drawn = matches!(change.what, ChangeKind::New | ChangeKind::Changed);
            can_look && drawn && canvas.board(&change.board).is_ok_and(Board::is_unseen)
        });
        Ok(Ok(FinishResponse {
            not_looked_at: drawn.map(|change| change.board.clone()).collect(),
            round: round.n,
            title: round.title(),
            already,
            changed: changed(&round),
            unanswered: brief(&round.unanswered()),
            not_drawn: undrawn.cloned().collect(),
            next: canvas.waiting().map(|round| Next {
                round: round.n,
                notes: round.notes.len(),
            }),
        }))
    };
    worker.on(&ask.canvas_id, end).await?.map_err(|(n, open)| {
        let named = open.iter().map(|note| format!("{} (\"{}\")", note.note, note.words));
        refuse(
            codes::UNANSWERED,
            format!(
                "round {n} has notes without an answer: {}. Answer each with canvas::notes::answer, then finish. \
                 Asked again now, it ends and they show \"Not answered\"",
                named.collect::<Vec<_>>().join(", ")
            ),
        )
    })
}

// ---- list ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoundsRequest {
    pub canvas_id: String,
    /// Only the ones before this round.
    #[serde(default)]
    pub before: Option<u32>,
    /// 30, 100 at most.
    #[serde(default)]
    pub limit: Option<usize>,
    /// An IANA timezone, such as America/Sao_Paulo: the answer has its
    /// `clock`.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RoundsResponse {
    /// The newest first.
    pub rounds: Vec<RoundHead>,
    /// There are older ones: ask again with `before`.
    pub more: bool,
    /// The ones among them that can't be read, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<UnreadableRound>,
    /// Nothing can be written to the engine's disk, and why: this is how the
    /// canvas was the last time something could.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_trouble: Option<String>,
    /// For its times, when `viewer_timezone` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<Clock>,
}

/// A round whose file somebody or something spoiled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UnreadableRound {
    pub round: u32,
    /// The file, on the engine's machine.
    pub file: String,
    pub why: String,
}

async fn list(worker: Arc<Worker>, ask: RoundsRequest) -> Res<RoundsResponse> {
    let zone = viewer(ask.viewer_timezone.as_deref())?;
    let limit = ask.limit.unwrap_or(30).clamp(1, 100);
    let look = move |canvas: &mut Canvas| {
        let watch = canvas.watch();
        let mut numbers = canvas.round_numbers()?;
        numbers.retain(|n| ask.before.is_none_or(|before| *n < before));
        let more = numbers.len() > limit;
        let (mut rounds, mut unreadable) = (Vec::new(), Vec::new());
        for n in numbers.into_iter().rev().take(limit) {
            // One that can't be read doesn't hide the others.
            match canvas.round(n) {
                Ok(round) => rounds.push(round_head(round, watch)),
                Err(refusal) => unreadable.push(UnreadableRound {
                    round: n,
                    file: canvas.path(&place(n)).display().to_string(),
                    why: refusal.message,
                }),
            }
        }
        let clock = zone.map(|zone| {
            let oldest = rounds.iter().map(|round| round.created_at);
            Clock::over(zone, oldest)
        });
        Ok(RoundsResponse {
            rounds,
            more,
            unreadable,
            disk_trouble: canvas.disk_trouble.clone(),
            clock,
        })
    };
    worker.look(&ask.canvas_id, look).await
}

// ---- get ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RoundRequest {
    pub canvas_id: String,
    pub round: u32,
    /// An IANA timezone, such as America/Sao_Paulo: the answer has its
    /// `clock`.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RoundResponse {
    #[serde(flatten)]
    pub head: RoundHead,
    /// Its notes with their answers.
    pub items: Vec<NoteView>,
    /// Each screen it changed, before and after. While it is being drawn, so
    /// far.
    pub boards: Vec<BeforeAfter>,
    /// The bytes of its screens aren't here any more: it can't be brought
    /// back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dropped: bool,
    /// They never were: the canvas came from another engine, and this round
    /// came without them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub without_look: bool,
    /// Nothing can be written to the engine's disk, and why: this is how the
    /// canvas was the last time something could.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_trouble: Option<String>,
    /// For its times, when `viewer_timezone` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<Clock>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BeforeAfter {
    pub board: String,
    pub title: String,
    pub what: ChangeKind,
    /// Missing: it wasn't there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<Side>,
    /// Missing: it isn't there any more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<Side>,
}

/// A screen on one side of a round.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Side {
    pub version: String,
    pub w: i32,
    pub h: i32,
    /// Empty: its bytes aren't here any more.
    pub files: Vec<PictureRef>,
}

fn side(canvas: &Canvas, scene: &Scene, id: &str) -> Option<Side> {
    let shown = scene.boards.iter().find(|shown| shown.id == id)?;
    let version = shown.version.as_deref()?;
    Some(Side {
        version: view::short(version),
        w: shown.w,
        h: shown.h,
        files: match canvas.is_kept(version) {
            true => view::pictures(&canvas.id, shown),
            false => Vec::new(),
        },
    })
}

async fn get(worker: Arc<Worker>, ask: RoundRequest) -> Res<RoundResponse> {
    let zone = viewer(ask.viewer_timezone.as_deref())?;
    let look = move |canvas: &mut Canvas| {
        let mut round = canvas.round(ask.round)?.clone();
        let before = round.before.clone().unwrap_or_default();
        let (after, changed_in_it) = canvas.shown_in(ask.round)?;
        round.changed = changed_in_it;
        let boards = changed(&round).into_iter().map(|change| BeforeAfter {
            before: side(canvas, &before, &change.board),
            after: side(canvas, &after, &change.board),
            board: change.board,
            title: change.title,
            what: change.what,
        });
        let boards: Vec<BeforeAfter> = boards.collect();
        let dropped = round.status.is_over() && canvas.is_lost(&after);
        let came = canvas.file.came.as_ref();
        let came_so = came.is_some_and(|came| came.without_look.contains(&ask.round));
        let items = notes(canvas, &round.notes, Some(&round));
        // Notes are written before the round they make is sent.
        let times = items.iter().map(|note| note.at).chain([round.created_at]);
        Ok(RoundResponse {
            clock: zone.map(|zone| Clock::over(zone, times)),
            head: round_head(&round, canvas.watch()),
            items,
            boards,
            dropped,
            without_look: dropped && came_so,
            disk_trouble: canvas.disk_trouble.clone(),
        })
    };
    worker.look(&ask.canvas_id, look).await
}

// ---- bring back ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BringBackRequest {
    pub canvas_id: String,
    /// The screens as they were after this round; 0 for before the first one.
    /// To undo round 5, bring back 4.
    pub round: u32,
    /// Only these screens. Missing: the whole canvas.
    #[serde(default)]
    pub boards: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BringBackResponse {
    /// The new round it made. Nothing after the old one is lost.
    pub round: RoundHead,
    /// The screens are back, and not all that goes with them could be written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_trouble: Option<String>,
}

async fn bring_back(worker: Arc<Worker>, ask: BringBackRequest) -> Res<BringBackResponse> {
    let caller = Caller::now();
    let session = caller.session();
    let back = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let only = ask.boards.filter(|boards| !boards.is_empty());
        let round = canvas.bring_back(ask.round, only, Some(caller.by()))?;
        Ok(BringBackResponse {
            round: round_head(&round, canvas.watch()),
            disk_trouble: canvas.disk_trouble.clone(),
        })
    };
    worker.on(&ask.canvas_id, back).await
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::rounds::start",
        "Begin a round",
        "Begins a round for something the person asked in the conversation, so that what you change now is kept together, \
         with what was asked. A round that is open and has nothing drawn yet, as after canvas::create with `boards`, \
         takes these words and goes on. Not for notes: canvas::notes::read begins theirs.",
        start,
    );
    book.function(
        "canvas::rounds::finish",
        "End a round",
        "Ends the round and says what changed since it began. The person gets the new screens with `summary` over them. \
         Refused once if a note has no answer.",
        finish,
    );
    book.function(
        "canvas::rounds::list",
        "See the rounds of a canvas",
        "The rounds of a canvas, the newest first: what was asked, what changed, and how far the open one is.",
        list,
    );
    book.function(
        "canvas::rounds::get",
        "See what a round changed",
        "One round: its notes with their answers, and each screen it changed before and after.",
        get,
    );
    book.function(
        "canvas::rounds::bring-back",
        "Bring an earlier round back",
        "Makes a new round whose screens are those of an earlier one, or takes only some screens from it. Nothing that \
         came after is lost.",
        bring_back,
    );
}
