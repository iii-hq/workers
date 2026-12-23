//! What a canvas looks like to who asks: the shapes the answers share.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::Res;
use crate::folder::Canvas;
use crate::folder::model::{
    Board, Brought, By, Change, ChangeKind, Kind, Note, Round, Said, Scene, Shown, Status,
};
use crate::folder::rounds::StepState;
use crate::folder::watched::{Trouble, Watch};
use crate::pictures::MOST_PIXELS;

/// Letters of a version that name it in an answer.
const VERSION: usize = 16;
/// Screens a round's line names.
const NAMED: usize = 60;

/// Bytes the iii app asks for in parts (`media.file`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileRef {
    /// Always `canvas::file`.
    #[serde(rename = "fn")]
    pub function: String,
    pub payload: FileOf,
    /// Names the content: the same key is always the same bytes.
    pub key: String,
}

/// One of a picture's sizes, for `Canvas.boards[].files` and `Image`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PictureRef {
    /// How many pixels wide it is.
    pub w: u32,
    #[serde(rename = "fn")]
    pub function: String,
    pub payload: FileOf,
    pub key: String,
}

/// Which bytes of a canvas.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileOf {
    pub canvas_id: String,
    /// A screen as it was at one moment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Pixels. Missing: the page itself, or the picture that a still screen is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// A file `canvas::export` made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export: Option<String>,
}

/// A version, short.
pub fn short(version: &str) -> String {
    version.chars().take(VERSION).collect()
}

/// The widths a page's picture is made in: small for a table full of them,
/// one to look at, and one to come close.
pub fn widths(w: i32, h: i32) -> Vec<u32> {
    let side = |side: i32| f64::from(side.max(1));
    // No larger than the browser draws, and no smaller.
    let most = (MOST_PIXELS * side(w) / side(h))
        .sqrt()
        .floor()
        .min(side(w) * 2.0);
    let full = most as u32;
    let small = (side(w) / 4.0).ceil().max(320.0).min(most) as u32;
    let mut widths = vec![small];
    widths.extend(
        [960]
            .into_iter()
            .filter(|width| small < *width && *width < full),
    );
    widths.extend((small < full).then_some(full));
    widths
}

fn file(canvas_id: &str, version: &str, width: Option<u32>) -> FileRef {
    let version = short(version);
    let key = match width {
        Some(width) => format!("{version}-{width}"),
        None => version.clone(),
    };
    FileRef {
        function: super::FILE.to_string(),
        payload: FileOf {
            canvas_id: canvas_id.to_string(),
            version: Some(version),
            width,
            export: None,
        },
        key,
    }
}

pub fn pictures(canvas_id: &str, shown: &Shown) -> Vec<PictureRef> {
    let Some(version) = &shown.version else {
        return Vec::new();
    };
    let widths = match shown.picture {
        true => vec![None],
        false => widths(shown.w, shown.h).into_iter().map(Some).collect(),
    };
    let natural = u32::try_from(shown.w).unwrap_or(1) * 2;
    widths
        .into_iter()
        .map(|width| {
            let file = file(canvas_id, version, width);
            PictureRef {
                w: width.unwrap_or(natural),
                function: file.function,
                payload: file.payload,
                key: file.key,
            }
        })
        .collect()
}

pub fn page(canvas_id: &str, shown: &Shown) -> Option<FileRef> {
    let version = shown.version.as_ref().filter(|_| !shown.picture)?;
    Some(file(canvas_id, version, None))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardKind {
    /// A page: it can be played.
    Live,
    /// A picture.
    Still,
}

/// How far a screen is, in the words of `Canvas.boards[].state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BoardState {
    /// Only its outline: it isn't drawn yet.
    Planned,
    /// It is being drawn now.
    Drawing,
    Ready,
}

/// A screen on the canvas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoardView {
    pub id: String,
    pub title: String,
    pub kind: BoardKind,
    pub state: BoardState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    /// Changes whenever the screen looks different.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Its picture at growing widths. Empty while it isn't drawn.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PictureRef>,
    /// The page whole, for `HtmlView.src`. Of a live screen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<FileRef>,
    /// Where its links go: what `HtmlView` says of a press, and the screen.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LinkTo>,
    /// When it was last drawn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn_at: Option<i64>,
    /// What the round shown, or the last one, did to it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<ChangeKind>,
    /// Why its file can't be shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trouble: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LinkTo {
    pub href: String,
    /// The screen it opens.
    pub board: String,
}

/// A group of screens, and where its name stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SectionView {
    pub id: String,
    pub title: String,
    /// The left and the top of its screens.
    pub x: i32,
    pub y: i32,
    pub boards: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoteState {
    /// Not sent yet.
    Draft,
    /// Sent, and its turn hasn't come.
    Waiting,
    /// The agent is on it.
    Doing,
    Done,
    /// The agent asked something back, and the person hasn't answered. It may
    /// have done a part of it already: then there is an `answer` too.
    Asked,
    /// Its round ended without an answer.
    NotAnswered,
}

/// Something said about a screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NoteView {
    pub id: String,
    /// Its number on the canvas: in its round, or among those not sent.
    pub n: usize,
    pub state: NoteState,
    /// The screen. Missing: it is about the whole canvas.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_title: Option<String>,
    /// The place, in fractions of the screen. Missing: all of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    pub words: String,
    pub by: By,
    pub at: i64,
    /// The note whose question it answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<SaidView>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub question: Option<SaidView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SaidView {
    pub text: String,
    pub at: i64,
}

impl From<&Said> for SaidView {
    fn from(said: &Said) -> Self {
        Self {
            text: said.text.clone(),
            at: said.at,
        }
    }
}

/// A round in a line of the strip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RoundHead {
    pub round: u32,
    pub kind: Kind,
    pub status: Status,
    pub title: String,
    /// What was asked in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// What the agent said when it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<By>,
    pub notes: usize,
    pub answered: usize,
    /// How far the screens it has to draw are, for `Blocks`: what was planned,
    /// what its notes are on, and what was drawn besides. A drawn screen that
    /// is `waiting` is going to change. Once it is over, what it did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<Step>,
    /// What it changed, once it is over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<Change>,
    /// How many it changed: `changed` names 60 at most.
    pub changes: usize,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_at: Option<i64>,
    /// No answer came for long enough to say so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stuck: bool,
    /// Why, in a sentence for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_stuck: Option<String>,
    /// When it waits for an agent that is busy with something else: since when
    /// that one is, as far as was seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_since: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brought: Option<Brought>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Step {
    pub board: String,
    pub state: StepState,
}

pub fn round_head(round: &Round, watch: Watch) -> RoundHead {
    let trouble = round.trouble(watch);
    let steps = round.steps();
    RoundHead {
        round: round.n,
        kind: round.kind,
        status: round.status,
        title: round.title(),
        about: round.about.clone(),
        summary: round.summary.clone(),
        by: round.by.clone(),
        notes: round.notes.len(),
        answered: round.notes.iter().filter(|note| note.is_answered()).count(),
        steps: steps
            .into_iter()
            .take(NAMED)
            .map(|(board, state)| Step { board, state })
            .collect(),
        changed: round.changed.iter().take(NAMED).cloned().collect(),
        changes: round.changed.len(),
        created_at: round.created_at,
        done_at: round.done_at,
        stuck: trouble.is_some(),
        why_stuck: trouble.map(|trouble| trouble.words(watch.now())),
        busy_since: trouble.and_then(Trouble::busy_since),
        brought: round.brought.clone(),
    }
}

/// The notes of a round, or the ones not sent when there is none.
pub fn notes(canvas: &Canvas, notes: &[Note], round: Option<&Round>) -> Vec<NoteView> {
    let status = round.map(|round| round.status);
    let mut doing = status == Some(Status::Drawing) && round.is_some_and(|r| r.read_at.is_some());
    // A question that a later note answers waits for nobody.
    let replied = |id: &str| {
        let later = canvas
            .file
            .notes
            .iter()
            .chain(canvas.waiting().into_iter().flat_map(|r| &r.notes));
        later
            .chain(notes)
            .any(|note| note.reply_to.as_deref() == Some(id))
    };
    notes
        .iter()
        .enumerate()
        .map(|(index, note)| {
            let state = match status {
                None => NoteState::Draft,
                _ if note.question.is_some() && !replied(&note.id) => NoteState::Asked,
                _ if note.is_answered() => NoteState::Done,
                Some(Status::Done | Status::Stopped) => NoteState::NotAnswered,
                Some(_) if std::mem::take(&mut doing) => NoteState::Doing,
                Some(_) => NoteState::Waiting,
            };
            note_view(canvas, note, index + 1, state)
        })
        .collect()
}

fn note_view(canvas: &Canvas, note: &Note, n: usize, state: NoteState) -> NoteView {
    let board = note.board.as_deref().and_then(|id| canvas.board(id).ok());
    NoteView {
        id: note.id.clone(),
        n,
        state,
        board: note.board.clone(),
        board_title: board.map(|board| board.title.clone()),
        x: note.x,
        y: note.y,
        words: note.words.clone(),
        by: note.by.clone(),
        at: note.at,
        reply_to: note.reply_to.clone(),
        answer: note.answer.as_ref().map(SaidView::from),
        question: note.question.as_ref().map(SaidView::from),
    }
}

/// The screen being drawn now, if one is.
pub fn being_drawn(canvas: &Canvas) -> Option<String> {
    let steps = canvas.drawing()?.steps();
    let now = steps
        .into_iter()
        .find(|(_, state)| *state == StepState::Drawing);
    now.map(|(board, _)| board)
}

/// The screens as they are now.
pub fn boards(canvas: &mut Canvas) -> Res<Vec<BoardView>> {
    let drawing = being_drawn(canvas);
    let last = canvas.round_numbers()?.last().copied();
    let changed = match last {
        Some(n) => canvas
            .round(n)
            .map(|round| round.changed.clone())
            .unwrap_or_default(),
        None => Vec::new(),
    };
    let canvas = &*canvas;
    canvas
        .file
        .boards
        .iter()
        .map(|board| {
            let mut view = board_view(&canvas.id, &Shown::from(board), &changed);
            if drawing.as_ref() == Some(&board.id) {
                view.state = BoardState::Drawing;
            }
            view.trouble = board.trouble.clone();
            view.drawn_at = board.version.is_some().then_some(board.drawn_at);
            view.links = links(canvas, board)?;
            Ok(view)
        })
        .collect()
}

/// The screens of an earlier moment. What was dropped has no picture.
pub fn boards_then(canvas: &Canvas, scene: &Scene, changed: &[Change]) -> Vec<BoardView> {
    let shown = scene.boards.iter().filter(|shown| shown.version.is_some());
    shown
        .map(|shown| {
            let kept = shown.version.as_deref().is_some_and(|v| canvas.is_kept(v));
            let mut view = board_view(&canvas.id, shown, changed);
            if !kept {
                view.files.clear();
                view.page = None;
            }
            view
        })
        .collect()
}

fn board_view(canvas_id: &str, shown: &Shown, changed: &[Change]) -> BoardView {
    let change = changed.iter().find(|change| change.board == shown.id);
    BoardView {
        id: shown.id.clone(),
        title: shown.title.clone(),
        kind: match shown.picture {
            true => BoardKind::Still,
            false => BoardKind::Live,
        },
        state: match shown.version {
            Some(_) => BoardState::Ready,
            None => BoardState::Planned,
        },
        section: shown.section.clone(),
        x: shown.x,
        y: shown.y,
        w: shown.w,
        h: shown.h,
        version: shown.version.as_deref().map(short),
        files: pictures(canvas_id, shown),
        page: page(canvas_id, shown),
        links: Vec::new(),
        drawn_at: None,
        change: change.map(|change| change.what),
        trouble: None,
    }
}

/// The links of a page that go to another screen.
fn links(canvas: &Canvas, board: &Board) -> Res<Vec<LinkTo>> {
    let Some(facts) = canvas.facts_of(&board.id)? else {
        return Ok(Vec::new());
    };
    let mut found: Vec<LinkTo> = Vec::new();
    for href in facts.links() {
        let known = found.iter().any(|link| link.href == href);
        if known || found.len() >= NAMED {
            continue;
        }
        if let Some(to) = leads_to(canvas, href) {
            found.push(LinkTo {
                href: href.to_string(),
                board: to,
            });
        }
    }
    Ok(found)
}

/// The screen a link names: by its file, or by its id.
pub fn leads_to(canvas: &Canvas, href: &str) -> Option<String> {
    if crate::page::has_scheme(href) || href.starts_with('#') {
        return None;
    }
    let end = href.find(['?', '#']).unwrap_or(href.len());
    let name = href[..end].rsplit('/').next()?;
    let name = percent_encoding::percent_decode_str(name)
        .decode_utf8()
        .ok()?;
    let stem = name.rsplit_once('.').map_or(&*name, |(stem, _)| stem);
    let boards = &canvas.file.boards;
    boards
        .iter()
        .find(|board| board.file.as_deref() == Some(&*name))
        .or_else(|| {
            boards
                .iter()
                .find(|board| !stem.is_empty() && board.id == stem)
        })
        .map(|board| board.id.clone())
}

pub fn sections(scene: &Scene) -> Vec<SectionView> {
    let views = scene.sections.iter().filter_map(|section| {
        let inside: Vec<&Shown> = scene
            .boards
            .iter()
            .filter(|board| board.section.as_ref() == Some(&section.id))
            .collect();
        Some(SectionView {
            id: section.id.clone(),
            title: section.title.clone(),
            x: inside.iter().map(|board| board.x).min()?,
            y: inside.iter().map(|board| board.y).min()?,
            boards: inside.len(),
        })
    });
    views.collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::testing::canvas;

    #[test]
    fn a_page_has_pictures_that_grow() {
        assert_eq!(widths(390, 844), [320, 780]);
        assert_eq!(widths(820, 1_180), [320, 960, 1_640]);
        assert_eq!(widths(1_440, 900), [360, 960, 2_880]);
        assert_eq!(widths(40, 40), [80]);
        for w in 40..=3_840 {
            for h in [40, 844, 3_000, 20_000] {
                let widths = widths(w, h);
                assert!(widths.is_sorted_by(|a, b| a < b), "{w} {h}");
                for width in widths {
                    let scale = f64::from(width) / f64::from(w);
                    let pixels = f64::from(w) * f64::from(h) * scale * scale;
                    assert!((0.25..=3.0).contains(&scale), "{w} {h} {width}");
                    assert!(pixels <= MOST_PIXELS, "{w} {h} {width}");
                }
            }
        }
    }

    #[test]
    fn a_link_leads_to_a_screen_by_its_file_or_its_id() {
        let box_ = canvas();
        box_.file("boards/My Payment.html", "<p>x");
        box_.draw("cart", "<a href='./My%20Payment.html?x=1#y'>1</a><a href='my-payment'>2</a><a href='gone.html'>3</a><a href='https://a.test/cart.html'>4</a><a href='#top'>5</a><a>6</a><a href='/boards/cart.html'>7</a>");
        let boards = box_.with(boards).unwrap();
        let cart = boards.iter().find(|board| board.id == "cart").unwrap();
        let links: Vec<_> = cart
            .links
            .iter()
            .map(|link| (link.href.as_str(), link.board.as_str()))
            .collect();
        assert_eq!(
            links,
            [
                ("./My%20Payment.html?x=1#y", "my-payment"),
                ("my-payment", "my-payment"),
                ("/boards/cart.html", "cart"),
            ]
        );
    }
}
