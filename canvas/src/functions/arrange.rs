//! Which screens a canvas has and where each stands.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use crate::caller::Caller;
use crate::error::{Res, bad};
use crate::folder::boards::Outline;
use crate::folder::model::Board;
use crate::folder::{Canvas, layout};
use crate::worker::Worker;

/// A screen to come.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardPlan {
    /// Its id, and its file's name: "payment" is `boards/payment.html`.
    /// Small letters, digits and hyphens.
    pub board: String,
    /// What a person calls it. Missing: made from the id.
    #[serde(default)]
    pub title: Option<String>,
    /// Points. Missing: a phone, 390 by 844. A screen that is drawn keeps the
    /// size it has, whatever is said here.
    #[serde(default)]
    pub w: Option<i32>,
    #[serde(default)]
    pub h: Option<i32>,
    /// The title of its group: "When it goes wrong". Made when there is none.
    #[serde(default)]
    pub section: Option<String>,
}

impl From<BoardPlan> for Outline {
    fn from(plan: BoardPlan) -> Self {
        Self {
            id: plan.board,
            title: plan.title,
            section: plan.section,
            at: (None, None),
            size: (plan.w, plan.h),
        }
    }
}

// ---- plan ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanRequest {
    pub canvas_id: String,
    /// The screens you will draw or change now, in the order you will. One
    /// that is drawn already is shown as going to change, and keeps its picture
    /// until you draw it again. What you planned before in this round stays.
    pub boards: Vec<BoardPlan>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct PlanResponse {
    pub round: u32,
    pub boards: Vec<Placed>,
}

/// Where a screen stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Placed {
    pub board: String,
    pub title: String,
    /// The title of its section, as the person reads it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub drawn: bool,
}

impl Placed {
    fn of(canvas: &Canvas, board: &Board) -> Self {
        let titled = |id: &String| {
            let mut sections = canvas.file.sections.iter();
            sections.find(|section| section.id == *id)
        };
        Self {
            board: board.id.clone(),
            title: board.title.clone(),
            section: board
                .section
                .as_ref()
                .and_then(titled)
                .map(|section| section.title.clone()),
            x: board.x,
            y: board.y,
            w: board.w,
            h: board.h,
            drawn: board.version.is_some(),
        }
    }
}

async fn plan(worker: Arc<Worker>, ask: PlanRequest) -> Res<PlanResponse> {
    let session = Caller::now().session();
    let outlines: Vec<Outline> = ask.boards.into_iter().map(Into::into).collect();
    let show = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let ids: Vec<String> = outlines.iter().map(|outline| outline.id.clone()).collect();
        let round = canvas.plan(outlines)?;
        let boards = ids.iter().filter_map(|id| canvas.board(id).ok());
        Ok(PlanResponse {
            round,
            boards: boards.map(|board| Placed::of(canvas, board)).collect(),
        })
    };
    worker.on(&ask.canvas_id, show).await
}

// ---- place ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceRequest {
    pub canvas_id: String,
    #[serde(default)]
    pub boards: Vec<PlaceOne>,
    /// Sections to call something else.
    #[serde(default)]
    pub sections: Vec<SectionTitle>,
    /// Puts every screen in rows, section by section. New ones go there by
    /// themselves until somebody chooses a place.
    #[serde(default)]
    pub tidy: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaceOne {
    pub board: String,
    /// Its left and its top, in points: leave 120 between two
    /// screens, and 300 over a row, where names stand.
    #[serde(default)]
    pub x: Option<i32>,
    #[serde(default)]
    pub y: Option<i32>,
    #[serde(default)]
    pub w: Option<i32>,
    #[serde(default)]
    pub h: Option<i32>,
    #[serde(default)]
    pub title: Option<String>,
    /// The title of its section, made when there is none. "" takes it out.
    #[serde(default)]
    pub section: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SectionTitle {
    pub section: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PlaceResponse {
    pub boards: Vec<Placed>,
    /// Screens that stand on another one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overlaps: Vec<String>,
}

async fn place(worker: Arc<Worker>, ask: PlaceRequest) -> Res<PlaceResponse> {
    let session = Caller::now().session();
    if ask.boards.is_empty() && ask.sections.is_empty() && !ask.tidy {
        return Err(bad("say in `boards` what goes where, or `tidy: true`"));
    }
    let outlines = ask.boards.into_iter().map(|one| Outline {
        id: one.board,
        title: one.title,
        section: one.section,
        at: (one.x, one.y),
        size: (one.w, one.h),
    });
    let outlines: Vec<Outline> = outlines.collect();
    let arrange = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        for named in &ask.sections {
            canvas.rename_section(&named.section, &named.title)?;
        }
        canvas.place(outlines, ask.tidy)?;
        Ok(PlaceResponse {
            boards: canvas
                .file
                .boards
                .iter()
                .map(|board| Placed::of(canvas, board))
                .collect(),
            overlaps: layout::overlaps(&canvas.file.boards),
        })
    };
    worker.on(&ask.canvas_id, arrange).await
}

// ---- remove ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRequest {
    pub canvas_id: String,
    pub boards: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RemoveResponse {
    pub removed: Vec<String>,
    /// The round it is told in. Missing: only outlines went.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
}

async fn remove(worker: Arc<Worker>, ask: RemoveRequest) -> Res<RemoveResponse> {
    let session = Caller::now().session();
    if ask.boards.is_empty() {
        return Err(bad("name in `boards` the screens to take off"));
    }
    let take_off = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        canvas.remove_boards(&ask.boards)?;
        Ok(RemoveResponse {
            removed: ask.boards,
            round: canvas.drawing().map(|round| round.n),
        })
    };
    worker.on(&ask.canvas_id, take_off).await
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::plan",
        "Show which screens are coming",
        "Says which screens you are about to draw or to change, so that the person sees what is coming and how far you \
         are: a new one is an outline at its size and in its section, one that is drawn keeps its picture until you draw \
         it again. What you draw without naming it here counts all the same.",
        plan,
    );
    book.function(
        "canvas::board::place",
        "Arrange the screens",
        "Moves, sizes, titles and groups several screens at once, or puts them all in rows with `tidy`. Screens go into \
         rows by themselves until somebody chooses a place.",
        place,
    );
    book.function(
        "canvas::board::remove",
        "Take screens off a canvas",
        "Takes screens off the canvas. The rounds before still have them, and canvas::rounds::bring-back brings them back.",
        remove,
    );
}
