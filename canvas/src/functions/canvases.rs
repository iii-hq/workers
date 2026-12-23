//! Canvases as a whole: starting one, finding one, what it holds.

use std::collections::BTreeMap;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::boards::BoardPlan;
use super::view::{
    self, BoardView, NoteView, PictureRef, RoundHead, SectionView, notes, round_head,
};
use crate::caller::Caller;
use crate::error::{Res, bad};
use crate::folder::library::Unreadable;
use crate::folder::model::{ChangeKind, Kind, Scene, Shown, Status};
use crate::folder::names::fold;
use crate::folder::{Canvas, What, line};
use crate::worker::Worker;

/// Rounds in the strip of `canvas::get`.
const STRIP: usize = 30;

/// A canvas without its screens.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Head {
    pub canvas_id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// Where its files are on the engine's machine.
    pub folder: String,
    /// The conversation that hears its notes. Missing: nobody does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AgentView {
    pub session_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

pub fn head(canvas: &Canvas) -> Head {
    let file = &canvas.file;
    Head {
        canvas_id: canvas.id.clone(),
        title: file.title.clone(),
        project: file.project.clone(),
        tags: file.tags.clone(),
        archived: file.archived,
        created_at: file.created_at,
        updated_at: file.updated_at,
        folder: canvas.dir.root().display().to_string(),
        agent: file.agent.as_ref().map(|agent| AgentView {
            session_id: agent.session_id.clone(),
            harness: agent.harness.clone(),
            title: agent.title.clone(),
        }),
    }
}

/// Why there are no pictures of the screens now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoPictures {
    /// `chromium_missing`: `browser::chromium::install` brings it.
    pub code: String,
    pub why: String,
}

fn no_pictures(worker: &Worker) -> Option<NoPictures> {
    worker.pictures.trouble().map(|refusal| NoPictures {
        code: match refusal.message.starts_with("chromium_missing") {
            true => "chromium_missing".to_string(),
            false => refusal.code.to_string(),
        },
        why: refusal.message,
    })
}

// ---- create ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateRequest {
    /// What it is about, in a few words: "Checkout in one page".
    pub title: String,
    /// The project it belongs to, by the name a person gives it.
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    /// The screens to come, in order, as in canvas::plan.
    #[serde(default)]
    pub boards: Vec<BoardPlan>,
    /// Your conversation, only if you run outside iii: Claude Code finds it in
    /// `III_SESSION_ID`. The person's notes reach it.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct CreateResponse {
    pub canvas_id: String,
    pub title: String,
    /// Where its files are: `boards/<id>.html` can be edited with any tool.
    pub folder: String,
    pub notes: Reach,
    /// The round being drawn, when screens were planned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
}

/// Whether the person's notes reach the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Reach {
    pub reach_you: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

async fn create(worker: Arc<Worker>, ask: CreateRequest) -> Res<CreateResponse> {
    let session = Caller::now().session(ask.session_id.as_deref())?;
    let project = project_from(ask.project.as_deref())?;
    let tags = tags_from(&ask.tags)?;
    let outlines: Vec<_> = ask.boards.into_iter().map(Into::into).collect();
    let title = ask.title;
    let (canvas_id, (title, folder, round)) = worker
        .off_thread(move |store| {
            store.create(&title, |canvas| {
                canvas.file.project = project;
                canvas.file.tags = tags;
                let round = match outlines.is_empty() {
                    true => None,
                    false => Some(canvas.plan(outlines)?),
                };
                let folder = canvas.dir.root().display().to_string();
                Ok((canvas.file.title.clone(), folder, round))
            })
        })
        .await?;
    let notes = match session {
        Some(session) => listen(&worker, &canvas_id, &session).await,
        None => Reach {
            reach_you: false,
            why_not: Some(
                "no conversation is known: say yours in `session_id`, or run canvas::notes::wait"
                    .to_string(),
            ),
        },
    };
    Ok(CreateResponse {
        canvas_id,
        title,
        folder,
        notes,
        round,
    })
}

/// Ties the conversation to the canvas. One that can't be reached doesn't stop
/// anything: its notes wait to be read.
pub async fn listen(worker: &Arc<Worker>, canvas_id: &str, session_id: &str) -> Reach {
    let tied = async {
        let agent = worker.agents.listen(canvas_id, session_id).await?;
        let tie = move |canvas: &mut Canvas| {
            canvas.tie(agent);
            Ok(())
        };
        worker.on(canvas_id, tie).await
    };
    match tied.await {
        Ok(()) => Reach {
            reach_you: true,
            why_not: None,
        },
        Err(refusal) => Reach {
            reach_you: false,
            why_not: Some(refusal.message),
        },
    }
}

fn project_from(project: Option<&str>) -> Res<Option<String>> {
    let project = project
        .map(|project| line(project, 80, "the project's name"))
        .transpose()?;
    Ok(project.filter(|project| !project.is_empty()))
}

fn tags_from(tags: &[String]) -> Res<Vec<String>> {
    let mut kept: Vec<String> = Vec::new();
    for tag in tags {
        let tag = line(tag.trim_start_matches('#'), 40, "a tag")?;
        if !tag.is_empty() && !kept.iter().any(|known| fold(known) == fold(&tag)) {
            kept.push(tag);
        }
    }
    if kept.len() > 20 {
        return Err(bad("a canvas has at most 20 tags"));
    }
    Ok(kept)
}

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
    /// Screens shown of each: 12, 300 at most.
    #[serde(default)]
    pub boards: Option<usize>,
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
    /// Folders that hold a canvas nobody can read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<UnreadableFolder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_pictures: Option<NoPictures>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Count {
    pub name: String,
    pub canvases: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct UnreadableFolder {
    pub folder: String,
    pub why: String,
}

impl From<Unreadable> for UnreadableFolder {
    fn from(from: Unreadable) -> Self {
        Self {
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
    /// The first screens, with their smallest picture.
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
    #[serde(skip_serializing_if = "Vec::is_empty")]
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

fn news(canvas: &mut Canvas) -> Res<Option<News>> {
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
        news.questions += asked.count();
    }
    news.boards = boards.len();
    Ok((news.rounds > 0).then_some(news))
}

fn row(canvas: &mut Canvas, most: usize) -> Res<Row> {
    let now = canvas.now;
    let open = canvas.drawing().or_else(|| canvas.waiting());
    let open = open.map(|round| round_head(round, now));
    let mut last = None;
    for n in canvas.round_numbers()?.into_iter().rev().take(5) {
        match canvas.round(n) {
            Ok(round) if round.status.is_over() => {
                last = Some(round_head(round, now));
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
    Ok(ListResponse {
        cursor: last.map(|row| format!("{}:{}", row.head.updated_at, row.head.canvas_id)),
        canvases: rows,
        total,
        projects,
        tags,
        archived: away,
        unreadable: unreadable.into_iter().map(Into::into).collect(),
        no_pictures,
    })
}

fn place_in_list(head: &Head) -> (i64, &str) {
    (head.updated_at, &head.canvas_id)
}

// ---- get ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetRequest {
    pub canvas_id: String,
    /// The screens as they were after this round. 0: before the first one.
    #[serde(default)]
    pub round: Option<u32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct GetResponse {
    pub canvas: Head,
    pub boards: Vec<BoardView>,
    pub sections: Vec<SectionView>,
    /// The notes not sent yet.
    pub notes: Vec<NoteView>,
    /// The round being drawn, with its notes and how far it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing: Option<OpenRound>,
    /// Notes sent that no agent read yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting: Option<OpenRound>,
    /// The last rounds, the newest first: 30 at most.
    pub rounds: Vec<RoundHead>,
    /// There are older ones: canvas::rounds::list.
    pub more_rounds: bool,
    /// The round whose screens these are, when one was asked for.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub news: Option<News>,
    /// Lines in agreed.md: canvas::agreed::read.
    pub agreed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_pictures: Option<NoPictures>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OpenRound {
    pub round: RoundHead,
    pub notes: Vec<NoteView>,
}

async fn get(worker: Arc<Worker>, ask: GetRequest) -> Res<GetResponse> {
    let no_pictures = no_pictures(&worker);
    let answer = worker
        .on(&ask.canvas_id, move |canvas| {
            let now = canvas.now;
            let numbers = canvas.round_numbers()?;
            let mut rounds = Vec::new();
            for n in numbers.iter().rev().take(STRIP) {
                if let Ok(round) = canvas.round(*n) {
                    rounds.push(round_head(round, now));
                }
            }
            let (boards, scene) = match ask.round {
                None => (view::boards(canvas)?, canvas.scene()),
                Some(n) => {
                    let scene: Scene = canvas.scene_after(n)?;
                    let changed = match n {
                        0 => Vec::new(),
                        n => canvas.round(n)?.changed.clone(),
                    };
                    (view::boards_then(canvas, &scene, &changed), scene)
                }
            };
            let news = news(canvas)?;
            let open = |status: Status| {
                let round = match status {
                    Status::Drawing => canvas.drawing(),
                    _ => canvas.waiting(),
                }?;
                Some(OpenRound {
                    round: round_head(round, now),
                    notes: notes(canvas, &round.notes, Some(round)),
                })
            };
            Ok(GetResponse {
                canvas: head(canvas),
                sections: view::sections(&scene),
                boards,
                notes: notes(canvas, &canvas.file.notes, None),
                drawing: open(Status::Drawing),
                waiting: open(Status::Sent),
                more_rounds: numbers.len() > STRIP,
                rounds,
                shown: ask.round,
                news,
                agreed: agreed_lines(&canvas.agreed().unwrap_or_default()),
                no_pictures,
            })
        })
        .await?;
    worker.bring_fonts(&answer.canvas.canvas_id);
    Ok(answer)
}

pub fn agreed_lines(text: &str) -> usize {
    text.lines().filter(|line| !line.trim().is_empty()).count()
}

// ---- update ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateRequest {
    pub canvas_id: String,
    #[serde(default)]
    pub title: Option<String>,
    /// "" takes it out of its project.
    #[serde(default)]
    pub project: Option<String>,
    /// All its tags from now on.
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    /// Puts it away, or back. Nothing of it is deleted.
    #[serde(default)]
    pub archived: Option<bool>,
    /// The person saw everything up to this round.
    #[serde(default)]
    pub seen_round: Option<u32>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct UpdateResponse {
    pub canvas: Head,
}

async fn update(worker: Arc<Worker>, ask: UpdateRequest) -> Res<UpdateResponse> {
    let project = match &ask.project {
        Some(project) => Some(project_from(Some(project))?),
        None => None,
    };
    let tags = ask.tags.as_deref().map(tags_from).transpose()?;
    let title = ask
        .title
        .map(|title| line(&title, 120, "the title"))
        .transpose()?;
    if title.as_ref().is_some_and(String::is_empty) {
        return Err(bad("a canvas needs a title"));
    }
    let change = move |canvas: &mut Canvas| {
        let before = canvas.file.clone();
        let file = &mut canvas.file;
        file.title = title.unwrap_or(file.title.clone());
        file.project = project.unwrap_or(file.project.clone());
        file.tags = tags.unwrap_or(file.tags.clone());
        file.archived = ask.archived.unwrap_or(file.archived);
        if let Some(seen) = ask.seen_round {
            file.seen_round = file.seen_round.max(seen.min(file.last_round));
        }
        if canvas.file != before {
            let when = before.updated_at;
            let seen = crate::folder::model::CanvasFile {
                seen_round: canvas.file.seen_round,
                ..before
            };
            let only_seen = canvas.file == seen;
            canvas.changed(What::Canvas);
            // Looking at a canvas doesn't put it first in the list.
            if only_seen {
                canvas.file.updated_at = when;
            }
        }
        Ok(UpdateResponse {
            canvas: head(canvas),
        })
    };
    worker.on(&ask.canvas_id, change).await
}

// ---- delete ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteRequest {
    pub canvas_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct DeleteResponse {
    pub canvas_id: String,
    pub title: String,
}

async fn delete(worker: Arc<Worker>, ask: DeleteRequest) -> Res<DeleteResponse> {
    let canvas_id = ask.canvas_id;
    let file = {
        let id = canvas_id.clone();
        worker.off_thread(move |store| store.delete(&id)).await?
    };
    if let Some(agent) = &file.agent {
        worker.agents.leave(agent).await;
    }
    Ok(DeleteResponse {
        canvas_id,
        title: file.title,
    })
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    pub boards: Vec<FoundOn>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct FoundOn {
    pub board: String,
    pub title: String,
    /// The words with a few around them.
    pub excerpt: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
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
            let files = shown.map(|shown| small(&canvas.id, &shown).files);
            FoundOn {
                board: found.board,
                title: found.title,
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
        Some(id) => vec![worker.on(&id, look).await?],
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

// ---- agreed ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgreedRequest {
    pub canvas_id: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct AgreedResponse {
    /// agreed.md: what the person and the agents settled, a line each.
    pub text: String,
    pub lines: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgreeRequest {
    pub canvas_id: String,
    /// The whole of it, in place of what is there.
    #[serde(default)]
    pub text: Option<String>,
    /// Lines to add at the end: "Prices always with R$".
    #[serde(default)]
    pub add: Vec<String>,
    /// Your conversation, only if you run outside iii (`III_SESSION_ID`).
    #[serde(default)]
    pub session_id: Option<String>,
}

fn agreed_view(text: String) -> AgreedResponse {
    let lines = text
        .lines()
        .map(|line| {
            line.trim()
                .trim_start_matches(['-', '*'])
                .trim()
                .to_string()
        })
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    AgreedResponse { text, lines }
}

async fn agreed(worker: Arc<Worker>, ask: AgreedRequest) -> Res<AgreedResponse> {
    worker
        .on(&ask.canvas_id, |canvas| canvas.agreed().map(agreed_view))
        .await
}

async fn agree(worker: Arc<Worker>, ask: AgreeRequest) -> Res<AgreedResponse> {
    if ask.text.is_none() && ask.add.is_empty() {
        return Err(bad(
            "say in `add` what was agreed, or the whole of it in `text`",
        ));
    }
    let lines = ask.add.iter().map(|added| line(added, 500, "a line"));
    let lines: Vec<String> = lines.collect::<Res<_>>()?;
    let session = Caller::now().session(ask.session_id.as_deref())?;
    let write = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let mut text = match ask.text {
            Some(text) => text,
            None => canvas.agreed()?,
        };
        let known = agreed_view(text.clone()).lines;
        for line in lines
            .iter()
            .filter(|line| !line.is_empty() && !known.contains(line))
        {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!("- {line}\n"));
        }
        canvas.agree(&text)?;
        canvas.agreed().map(agreed_view)
    };
    worker.on(&ask.canvas_id, write).await
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::create",
        "Start a canvas",
        "Starts a canvas: a surface where the person sees the screens you draw, plays them and writes notes on them. \
         Name in `boards` the screens to come and their outlines are there at once; then draw each with \
         canvas::board::write. `notes.reach_you` says whether the person's notes come to this conversation by themselves.",
        create,
    );
    book.function(
        "canvas::list",
        "See every canvas",
        "Every canvas of this engine, the last changed first, with its screens' places and pictures, what is being drawn \
         and what the person hasn't seen, and how many there are per project and per tag.",
        list,
    );
    book.function(
        "canvas::get",
        "Open a canvas",
        "All that is on a canvas: its screens, sections, notes not sent, the round being drawn and the last ones. With \
         `round`, the screens as they were after it. To read a screen's HTML there is canvas::board::read, and to see \
         it canvas::look.",
        get,
    );
    book.function(
        "canvas::update",
        "Rename, tag or archive a canvas",
        "Changes a canvas's title, project or tags, or puts it away. `seen_round` says that the person saw everything up \
         to that round.",
        update,
    );
    book.function(
        "canvas::delete",
        "Delete a canvas for good",
        "Deletes a canvas with its folder: screens, rounds and notes. Only a person does this; to put one away there is \
         canvas::update with `archived`.",
        delete,
    );
    book.function(
        "canvas::find",
        "Find words on any screen",
        "The screens of every canvas on which these words can be read, with the words around them.",
        find,
    );
    book.function(
        "canvas::agreed::read",
        "See what was agreed",
        "What the person and the agents settled for this canvas (agreed.md). Read it before you draw.",
        agreed,
    );
    book.function(
        "canvas::agreed::write",
        "Write down what was agreed",
        "Keeps what the person decided and every later screen must follow: `add` puts lines at the end, `text` replaces \
         the whole. One plain line for each: \"Prices always with R$\".",
        agree,
    );
}
