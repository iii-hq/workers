//! A canvas as a whole: starting one, what it holds, what was agreed.

use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::arrange::BoardPlan;
use super::list::{News, news};
use super::view::{self, BoardView, NoteView, RoundHead, SectionView, notes, round_head};
use crate::caller::Caller;
use crate::error::{Res, bad, not_found};
use crate::folder::model::{Agent, Scene, Status};
use crate::folder::names::fold;
use crate::folder::{Canvas, What, line};
use crate::ready::NO_CHROMIUM;
use crate::worker::Worker;
use crate::zone::{Clock, viewer};

/// Rounds in the strip of `canvas::get`.
pub(super) const STRIP: usize = 30;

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
    /// What people call the harness: "Claude Code".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness_name: Option<String>,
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
        agent: file.agent.as_ref().map(agent_view),
    }
}

pub fn agent_view(agent: &Agent) -> AgentView {
    AgentView {
        session_id: agent.session_id.clone(),
        harness: agent.harness.clone(),
        harness_name: agent.harness_name.clone(),
        title: agent.title.clone(),
    }
}

/// Why there are no pictures of the screens now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoPictures {
    /// `chromium_missing`: canvas::pictures brings it.
    pub code: String,
    pub why: String,
}

pub(super) fn no_pictures(worker: &Worker) -> Option<NoPictures> {
    worker.pictures.trouble().map(|refusal| NoPictures {
        code: match refusal.message.starts_with(NO_CHROMIUM) {
            true => NO_CHROMIUM.to_string(),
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Reach {
    pub reach_you: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
}

async fn create(worker: Arc<Worker>, ask: CreateRequest) -> Res<CreateResponse> {
    let session = Caller::now().session();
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

// ---- get ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetRequest {
    pub canvas_id: String,
    /// The screens as they were after this round. 0: before the first one.
    #[serde(default)]
    pub round: Option<u32>,
    /// An IANA timezone, such as America/Sao_Paulo: the answer has its
    /// `clock`.
    #[serde(default)]
    pub viewer_timezone: Option<String>,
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
    /// Bytes its old versions and pictures take on disk, once they are over
    /// 500 MB. They go as rounds grow old: `keep_days` of canvas::settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_bytes: Option<u64>,
    /// Nothing can be written to the engine's disk, and why: this is how the
    /// canvas was the last time something could.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_trouble: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_pictures: Option<NoPictures>,
    /// For its times, when `viewer_timezone` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clock: Option<Clock>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct OpenRound {
    pub round: RoundHead,
    pub notes: Vec<NoteView>,
}

async fn get(worker: Arc<Worker>, ask: GetRequest) -> Res<GetResponse> {
    let zone = viewer(ask.viewer_timezone.as_deref())?;
    let no_pictures = no_pictures(&worker);
    let mut answer = worker
        .look(&ask.canvas_id, move |canvas| {
            let watch = canvas.watch();
            let numbers = canvas.round_numbers()?;
            let mut rounds = Vec::new();
            for n in numbers.iter().rev().take(STRIP) {
                if let Ok(round) = canvas.round(*n) {
                    rounds.push(round_head(round, watch));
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
                    round: round_head(round, watch),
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
                history_bytes: canvas.heavy_history()?,
                disk_trouble: canvas.disk_trouble.clone(),
                no_pictures,
                clock: None,
            })
        })
        .await?;
    answer.clock = zone.map(|zone| Clock::over(zone, times(&answer)));
    worker.bring_fonts(&answer.canvas.canvas_id);
    Ok(answer)
}

/// Every time in an answer that can be the oldest.
fn times(answer: &GetResponse) -> impl Iterator<Item = i64> {
    let open = || answer.drawing.iter().chain(&answer.waiting);
    let rounds = answer.rounds.iter().chain(open().map(|open| &open.round));
    let notes = answer
        .notes
        .iter()
        .chain(open().flat_map(|open| &open.notes));
    [answer.canvas.created_at, answer.canvas.updated_at]
        .into_iter()
        .chain(answer.boards.iter().filter_map(|board| board.drawn_at))
        .chain(rounds.map(|round| round.created_at))
        .chain(notes.map(|note| note.at))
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
    /// Lines to take out, as `lines` of canvas::agreed::read has them.
    #[serde(default)]
    pub remove: Vec<String>,
}

/// A line of it without its mark.
fn bare(line: &str) -> &str {
    line.trim().trim_start_matches(['-', '*']).trim()
}

fn agreed_view(text: String) -> AgreedResponse {
    let lines = text
        .lines()
        .map(|line| bare(line).to_string())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    AgreedResponse { text, lines }
}

async fn agreed(worker: Arc<Worker>, ask: AgreedRequest) -> Res<AgreedResponse> {
    worker
        .look(&ask.canvas_id, |canvas| canvas.agreed().map(agreed_view))
        .await
}

async fn agree(worker: Arc<Worker>, ask: AgreeRequest) -> Res<AgreedResponse> {
    if ask.text.is_none() && ask.add.is_empty() && ask.remove.is_empty() {
        return Err(bad(
            "say in `add` what was agreed, in `remove` what isn't any more, or the whole of it in `text`",
        ));
    }
    let lines = ask.add.iter().map(|added| line(added, 500, "a line"));
    let lines: Vec<String> = lines.collect::<Res<_>>()?;
    let session = Caller::now().session();
    let write = move |canvas: &mut Canvas| {
        canvas.may_draw(session.as_deref())?;
        let mut text = match ask.text {
            Some(text) => text,
            None => canvas.agreed()?,
        };
        for gone in &ask.remove {
            let had = text.lines().count();
            let left = text.lines().filter(|line| bare(line) != bare(gone));
            let left: String = left.map(|line| format!("{line}\n")).collect();
            if left.lines().count() == had {
                let gone: String = gone.chars().take(80).collect();
                return Err(not_found(format!(
                    "no line says {gone:?}. canvas::agreed::read has them as they are"
                )));
            }
            text = left;
        }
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
         Name in `boards` the screens to come: their outlines are there at once and the first round is open. Then draw \
         each with canvas::board::write. `notes.reach_you` says whether the person's notes come to this conversation by themselves.",
        create,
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
        "canvas::agreed::read",
        "See what was agreed",
        "What the person and the agents settled for this canvas (agreed.md). Read it before you draw.",
        agreed,
    );
    book.function(
        "canvas::agreed::write",
        "Write down what was agreed",
        "Keeps what the person said or accepted and every later screen must follow: `add` puts lines at the end, `remove` \
         takes lines out, `text` replaces the whole. One plain line for each, with its exceptions: \"Prices always with \
         R$, but in the list\".",
        agree,
    );
}
