//! Every canvas in a list, what is new in each, and words on their screens.

use std::collections::BTreeMap;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::canvases::{Head, NoPictures, STRIP, head, no_pictures};
use super::view::{self, PictureRef, RoundHead, round_head};
use crate::caller::Caller;
use crate::error::{Res, bad};
use crate::folder::Canvas;
use crate::folder::library::Unreadable;
use crate::folder::model::{ChangeKind, Kind, Shown};
use crate::folder::names::fold;
use crate::worker::Worker;
use crate::zone::{Clock, viewer};

// ---- list ----

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListRequest {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub tag: Option<String>,
    /// Words of the title, the project or a tag. For words on the screens
    /// there is canvas::find.
    #[serde(default)]
    pub text: Option<String>,
    /// true: only the ones put away. Missing or false: only the others.
    #[serde(default)]
    pub archived: Option<bool>,
    /// Canvases in one answer: 50, 200 at most.
    #[serde(default)]
    pub limit: Option<usize>,
    /// `cursor` of the answer before.
    #[serde(default)]
    pub cursor: Option<String>,
    /// Only what tells one canvas from another: its title, project, tags, times,
    /// agent, and how many screens it has. An agent gets it so unless it says
    /// false.
    #[serde(default)]
    pub brief: Option<bool>,
    /// Screens shown of each: 12, 300 at most.
    #[serde(default)]
    pub boards: Option<usize>,
    /// An IANA timezone, such as America/Sao_Paulo: the answer has its
    /// `clock`.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct ListResponse {
    /// The last changed first.
    pub canvases: Vec<Row>,
    /// How many there are, in all the pages.
    pub total: usize,
    /// Missing: that was all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Every project, whatever `project` and `tag` leave out.
    pub projects: Vec<Count>,
    pub tags: Vec<Count>,
    /// How many are put away.
    pub archived: usize,
    /// Canvases nobody can read, and why. Whatever `project`, `tag` and `text`
    /// leave out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<UnreadableFolder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_pictures: Option<NoPictures>,
    /// For its times, when `viewer_timezone` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<Clock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Count {
    pub name: String,
    pub canvases: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UnreadableFolder {
    /// canvas::delete takes it.
    pub canvas_id: String,
    /// On the engine's machine.
    pub folder: String,
    pub why: String,
}

impl From<Unreadable> for UnreadableFolder {
    fn from(from: Unreadable) -> Self {
        Self {
            canvas_id: from.canvas_id,
            folder: from.folder,
            why: from.why,
        }
    }
}

/// A canvas in a list.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Row {
    #[serde(flatten)]
    pub head: Head,
    /// The first screens, with their smallest picture. None in a brief answer,
    /// which leaves out `open`, `last` and `news` too.
    pub boards: Vec<BoardSmall>,
    /// How many screens it has.
    pub board_count: usize,
    /// Notes written and not sent.
    pub drafts: usize,
    /// The round being drawn, or whose notes nobody read yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open: Option<RoundHead>,
    /// The last one that ended.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<RoundHead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub news: Option<News>,
    /// Nothing can be written to the engine's disk, and why: this is how the
    /// canvas was the last time something could.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_trouble: Option<String>,
}

impl Row {
    fn brief(self) -> Self {
        Self {
            boards: Vec::new(),
            open: None,
            last: None,
            news: None,
            ..self
        }
    }
}

/// What the person hasn't seen: canvas::update `{seen_round}` says they did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct News {
    /// Rounds that ended since, and the last of them.
    pub rounds: usize,
    pub round: u32,
    /// Screens they drew or changed.
    pub boards: usize,
    /// Questions the agent asks.
    #[serde(default, skip_serializing_if = "is_none")]
    pub questions: usize,
}

fn is_none(count: &usize) -> bool {
    *count == 0
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BoardSmall {
    pub id: String,
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub drawn: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PictureRef>,
}

fn small(canvas_id: &str, shown: &Shown) -> BoardSmall {
    let mut files = view::pictures(canvas_id, shown);
    files.truncate(1);
    BoardSmall {
        id: shown.id.clone(),
        title: shown.title.clone(),
        x: shown.x,
        y: shown.y,
        w: shown.w,
        h: shown.h,
        drawn: shown.version.is_some(),
        files,
    }
}

pub(super) fn news(canvas: &mut Canvas) -> Res<Option<News>> {
    let seen = canvas.file.seen_round;
    let mut news = News::default();
    let mut boards = std::collections::BTreeSet::new();
    for n in canvas.round_numbers()?.into_iter().rev().take(STRIP) {
        if n <= seen {
            break;
        }
        let Ok(round) = canvas.round(n) else { continue };
        // The person brought it back themselves.
        if !round.status.is_over() || round.kind == Kind::Brought {
            continue;
        }
        news.rounds += 1;
        news.round = news.round.max(n);
        let drawn = |what| matches!(what, ChangeKind::New | ChangeKind::Changed);
        let changed = round.changed.iter().filter(|change| drawn(change.what));
        boards.extend(changed.map(|change| change.board.clone()));
        let asked = round.notes.iter().filter(|note| note.question.is_some());
        let asked: Vec<_> = asked.cloned().collect();
        news.questions += asked.iter().filter(|note| canvas.is_asking(note)).count();
    }
    news.boards = boards.len();
    Ok((news.rounds > 0).then_some(news))
}

fn row(canvas: &mut Canvas, most: usize) -> Res<Row> {
    let watch = canvas.watch();
    let open = canvas.drawing().or_else(|| canvas.waiting());
    let open = open.map(|round| round_head(round, watch));
    let mut last = None;
    for n in canvas.round_numbers()?.into_iter().rev().take(5) {
        match canvas.round(n) {
            Ok(round) if round.status.is_over() => {
                last = Some(round_head(round, watch));
                break;
            }
            _ => {}
        }
    }
    let scene = canvas.scene();
    Ok(Row {
        head: head(canvas),
        boards: scene
            .boards
            .iter()
            .take(most)
            .map(|shown| small(&canvas.id, shown))
            .collect(),
        board_count: scene.boards.len(),
        drafts: canvas.file.notes.len(),
        open,
        last,
        news: news(canvas)?,
        disk_trouble: canvas.disk_trouble.clone(),
    })
}

/// Counts names that differ only in capitals and accents as one.
fn count<'a>(names: impl Iterator<Item = &'a String>) -> Vec<Count> {
    let mut counts: BTreeMap<String, Count> = BTreeMap::new();
    for name in names {
        let count = counts.entry(fold(name)).or_insert_with(|| Count {
            name: name.clone(),
            canvases: 0,
        });
        count.canvases += 1;
    }
    counts.into_values().collect()
}

async fn list(worker: Arc<Worker>, ask: ListRequest) -> Res<ListResponse> {
    let zone = viewer(ask.viewer_timezone.as_deref())?;
    // What a screen shows is long, and a model reads all of it.
    let brief = ask.brief.unwrap_or(Caller::now().agent);
    let no_pictures = no_pictures(&worker);
    let most = ask.boards.unwrap_or(12).min(300);
    let limit = ask.limit.unwrap_or(50).clamp(1, 200);
    let (rows, unreadable) = worker
        .off_thread(move |store| store.each(|canvas| row(canvas, most)))
        .await?;
    let away = rows.iter().filter(|row| row.head.archived).count();
    let wanted = ask.archived.unwrap_or(false);
    let mut rows: Vec<Row> = rows
        .into_iter()
        .filter(|row| row.head.archived == wanted)
        .collect();
    let projects = count(rows.iter().filter_map(|row| row.head.project.as_ref()));
    let tags = count(rows.iter().flat_map(|row| &row.head.tags));
    let like = |named: &Option<String>, name: &str| {
        named
            .as_ref()
            .is_none_or(|named| fold(named.trim()) == fold(name))
    };
    let text = ask
        .text
        .as_deref()
        .map(|text| fold(text.trim()))
        .unwrap_or_default();
    rows.retain(|Row { head, .. }| {
        let project = head.project.as_deref().unwrap_or_default();
        let has = |words: &str| fold(words).contains(&text);
        (ask.project.is_none() || like(&ask.project, project))
            && (ask.tag.is_none() || head.tags.iter().any(|tag| like(&ask.tag, tag)))
            && (text.is_empty()
                || has(&head.title)
                || has(project)
                || head.tags.iter().any(|t| has(t)))
    });
    rows.sort_by(|a, b| place_in_list(&b.head).cmp(&place_in_list(&a.head)));
    let total = rows.len();
    if let Some(cursor) = &ask.cursor {
        let after = cursor
            .split_once(':')
            .and_then(|(at, id)| Some((at.parse::<i64>().ok()?, id)))
            .ok_or_else(|| bad("`cursor` is the one an answer gave"))?;
        rows.retain(|row| place_in_list(&row.head) < after);
    }
    let more = rows.len() > limit;
    rows.truncate(limit);
    let last = rows.last().filter(|_| more);
    let clock = zone.map(|zone| {
        let rounds = |row: &Row| {
            row.open
                .iter()
                .chain(&row.last)
                .map(|round| round.created_at)
                .min()
        };
        let oldest = |row: &Row| {
            let head = row.head.created_at.min(row.head.updated_at);
            rounds(row).map_or(head, |at| at.min(head))
        };
        Clock::over(zone, rows.iter().map(oldest))
    });
    Ok(ListResponse {
        cursor: last.map(|row| format!("{}:{}", row.head.updated_at, row.head.canvas_id)),
        canvases: match brief {
            true => rows.into_iter().map(Row::brief).collect(),
            false => rows,
        },
        total,
        projects,
        tags,
        archived: away,
        unreadable: unreadable.into_iter().map(Into::into).collect(),
        no_pictures,
        clock,
    })
}

fn place_in_list(head: &Head) -> (i64, &str) {
    (head.updated_at, &head.canvas_id)
}

// ---- find ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FindRequest {
    /// Words as they stand on a screen. Capitals and accents don't matter.
    pub text: String,
    /// Look only in this canvas.
    #[serde(default)]
    pub canvas_id: Option<String>,
    /// Screens in the answer: 100, 500 at most.
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FindResponse {
    pub canvases: Vec<FoundIn>,
    /// How many screens show them, in this answer.
    pub found: usize,
    /// There are more than `limit`.
    pub more: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FoundIn {
    pub canvas_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    pub boards: Vec<FoundOn>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FoundOn {
    pub board: String,
    pub title: String,
    /// Its size, in points.
    #[serde(default)]
    pub w: i32,
    #[serde(default)]
    pub h: i32,
    /// The words with a few around them.
    pub excerpt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PictureRef>,
}

async fn find(worker: Arc<Worker>, ask: FindRequest) -> Res<FindResponse> {
    let text = ask.text.trim().to_string();
    if text.is_empty() || text.chars().count() > 200 {
        return Err(bad("say in `text` up to 200 letters to look for"));
    }
    let limit = ask.limit.unwrap_or(100).clamp(1, 500);
    let look = move |canvas: &mut Canvas| {
        let boards = canvas.find(&text)?.into_iter().map(|found| {
            let shown = canvas.board(&found.board).map(Shown::from);
            let (w, h) = shown.as_ref().map_or((0, 0), |shown| (shown.w, shown.h));
            let files = shown.map(|shown| small(&canvas.id, &shown).files);
            FoundOn {
                board: found.board,
                title: found.title,
                w,
                h,
                excerpt: found.excerpt,
                files: files.unwrap_or_default(),
            }
        });
        Ok(FoundIn {
            boards: boards.collect(),
            canvas_id: canvas.id.clone(),
            title: canvas.file.title.clone(),
            project: canvas.file.project.clone(),
            archived: canvas.file.archived,
        })
    };
    let mut canvases = match ask.canvas_id {
        Some(id) => vec![worker.look(&id, look).await?],
        None => worker.off_thread(move |store| store.each(look)).await?.0,
    };
    canvases.retain(|canvas| !canvas.boards.is_empty());
    let (mut found, mut more) = (0, false);
    for canvas in &mut canvases {
        let room = limit - found;
        more |= canvas.boards.len() > room;
        canvas.boards.truncate(room);
        found += canvas.boards.len();
    }
    canvases.retain(|canvas| !canvas.boards.is_empty());
    Ok(FindResponse {
        canvases,
        found,
        more,
    })
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::list",
        "See every canvas",
        "Every canvas of this engine, the last changed first, whoever drew it, and how many there are per project and per \
         tag. For an agent, one short row each: say `text`, `project` or `tag` to find the one somebody speaks of. For a \
         screen, also its screens' places and pictures, what is being drawn and what the person hasn't seen.",
        list,
    );
    book.function(
        "canvas::find",
        "Find words on any screen",
        "The screens of every canvas on which these words can be read, with the words around them.",
        find,
    );
}
