//! Seeing the screens, and what looks wrong with them.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::block::Block;
use super::view::{short, widths};
use crate::caller::Caller;
use crate::check::measured::{Measured, Under};
use crate::check::{self, Checked, Finding};
use crate::error::{Refusal, Res, bad, codes, refuse};
use crate::folder::Canvas;
use crate::folder::model::Board;
use crate::page::kind;
use crate::page::version::Source;
use crate::pictures::Screen;
use crate::words::named;
use crate::worker::Worker;

/// Screens in one look: each is a picture a model has to read.
const AT_ONCE: usize = 6;
/// Screens in one check.
const CHECKED: usize = 40;
/// How long an answer waits for its drawings: whoever asked waits too, and
/// gives up at some point.
pub const PATIENCE: Duration = Duration::from_secs(20);

/// Does all of it at once, and answers with what is done in time. The rest
/// goes on: it is there when it is asked for again.
pub async fn in_time<T: Send + 'static>(
    works: impl IntoIterator<Item = impl Future<Output = T> + Send + 'static>,
    limit: Duration,
) -> Vec<Option<T>> {
    let ends = tokio::time::Instant::now() + limit;
    let works: Vec<_> = works.into_iter().map(tokio::spawn).collect();
    let mut done = Vec::new();
    for work in works {
        let answer = tokio::time::timeout_at(ends, work).await;
        done.push(answer.ok().and_then(Result::ok));
    }
    done
}

/// The screens somebody named, or all of them, up to `most`; and the ones
/// left for another call.
fn pick(canvas: &Canvas, named: &[String], most: usize) -> Res<(Vec<Board>, Vec<String>)> {
    let mut boards = Vec::new();
    match named.is_empty() {
        true => {
            let drawn = |board: &&Board| board.version.is_some() || board.trouble.is_some();
            boards.extend(canvas.file.boards.iter().filter(drawn).cloned());
        }
        false => {
            for id in named {
                boards.push(canvas.board(id)?.clone());
            }
        }
    }
    let rest = boards.split_off(most.min(boards.len()));
    Ok((boards, rest.into_iter().map(|board| board.id).collect()))
}

// ---- look ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LookRequest {
    pub canvas_id: String,
    /// The screens to look at, 6 in one call. Missing: the first ones.
    #[serde(default)]
    pub boards: Vec<String>,
    /// How many pixels wide each picture is. Missing: large enough to read.
    #[serde(default)]
    pub width: Option<u32>,
    /// The pictures in the answer itself, in base64: only if you can't open
    /// files of the engine's machine. An agent of the harness gets them so by
    /// itself.
    #[serde(default)]
    pub bytes: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LookResponse {
    /// For each screen its name with what looks wrong, then where its picture
    /// is, or the picture itself.
    pub content: Vec<Block>,
    pub details: LookDetails,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LookDetails {
    pub boards: Vec<Looked>,
    /// Nothing can be written to the engine's disk, and why: these are the
    /// screens as they were the last time something could.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk_trouble: Option<String>,
    /// Screens left out: name them in another call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Looked {
    pub board: String,
    pub title: String,
    pub version: String,
    /// The size of the screen, in points.
    pub w: i32,
    pub h: i32,
    /// The picture on the engine's machine. Missing: there is none, and
    /// `why_not` says why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    pub findings: Vec<Finding>,
    /// What nobody can tell without looking: colours over a picture.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cant_tell: Vec<String>,
    /// What is as it should be if you meant it: a page that goes on below the
    /// screen, a lower half with nothing in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remarks: Vec<String>,
}

/// Wide enough to read, and not so wide that a model gets it made smaller.
fn legible(w: i32, h: i32) -> u32 {
    let points = u32::try_from(w).unwrap_or(1);
    let wide = if points <= 800 {
        points * 2
    } else {
        points.min(1_600)
    };
    let largest = widths(w, h).pop().unwrap_or(wide);
    wide.max(points.div_ceil(4)).min(largest)
}

/// A screen somebody looks at.
pub struct Sight {
    pub board: Board,
    pub screen: Screen,
}

impl Sight {
    pub fn of(canvas: &Canvas, board: Board) -> Res<Self> {
        let Some(version_id) = board.version.clone() else {
            let why = board.trouble.as_deref().unwrap_or("it isn't drawn yet");
            return Err(bad(format!("{}: {why}", board.id)));
        };
        let screen = Screen {
            canvas_id: canvas.id.clone(),
            version: canvas.version(&version_id)?,
            version_id,
        };
        Ok(Self { board, screen })
    }
}

async fn look(worker: Arc<Worker>, ask: LookRequest) -> Res<LookResponse> {
    let inside = ask.bytes || Caller::now().sees;
    // A picture with the wrong letters would be judged for them.
    worker.with_fonts(&ask.canvas_id).await?;
    let only = ask.boards.clone();
    let (sights, more, disk_trouble) = worker
        .look(&ask.canvas_id, move |canvas| {
            let (boards, more) = pick(canvas, &only, AT_ONCE)?;
            let mut sights = Vec::new();
            for board in boards {
                let findings = check::of_page(canvas, &board.id)?;
                sights.push((Arc::new(Sight::of(canvas, board)?), findings));
            }
            Ok((sights, more, canvas.disk_trouble.clone()))
        })
        .await?;
    if sights.is_empty() {
        return Err(bad(
            "nothing is drawn yet: canvas::board::write draws a screen",
        ));
    }
    let shots = sights.iter().map(|(sight, _)| {
        let (worker, sight, width) = (worker.clone(), sight.clone(), ask.width);
        async move { picture(&worker, &sight, width, &[]).await }
    });
    let shots = in_time(shots.collect::<Vec<_>>(), PATIENCE).await;
    let shots: Vec<Res<Seen>> = shots.into_iter().map(late).collect();
    if let Some(Err(first)) = shots.iter().find(|_| shots.iter().all(Res::is_err)) {
        return Err(first.clone());
    }
    remember(&worker, &ask.canvas_id, &sights, &shots).await;
    let (mut content, mut boards) = (Vec::new(), Vec::new());
    content.extend(disk_trouble.clone().map(Block::text));
    for ((sight, findings), shot) in sights.into_iter().zip(shots) {
        let board = &sight.board;
        let (seen, measured) = match shot {
            Ok(mut seen) => {
                let measured = seen.measured.take();
                (Ok(seen), Ok(measured))
            }
            Err(refusal) => (Err(refusal), Ok(None)),
        };
        let unmeasured = !board.is_picture() && matches!((&seen, &measured), (Ok(_), Ok(None)));
        let mut checked = Checked::new(board.id.clone(), board.title.clone(), findings, measured);
        if unmeasured {
            let all = "all of it: this page doesn't let itself be measured";
            checked.cant_tell.push(all.to_string());
        }
        let mut said = format!(
            "{} ({}), {} by {}",
            board.id,
            named(&board.title),
            board.w,
            board.h
        );
        for finding in &checked.findings {
            said.push_str(&format!("\n- {}", finding.detail));
            if let Some(selector) = &finding.selector {
                said.push_str(&format!(" [{selector}]"));
            }
        }
        for unsure in &checked.cant_tell {
            said.push_str(&format!("\n- look for yourself at {unsure}"));
        }
        for remark in &checked.remarks {
            said.push_str(&format!("\n- no fault: {remark}"));
        }
        let (path, why_not) = match seen {
            Ok(Seen {
                path: Some(path), ..
            }) if !inside => {
                content.push(Block::text(format!("{said}\nPicture: {path}")));
                (Some(path), None)
            }
            Ok(seen) => {
                content.push(Block::text(said));
                content.push(Block::image(seen.mime, STANDARD.encode(seen.bytes)));
                (seen.path, None)
            }
            Err(refusal) => {
                content.push(Block::text(format!(
                    "{said}\nNo picture: {}",
                    refusal.message
                )));
                (None, Some(refusal.message))
            }
        };
        boards.push(Looked {
            version: short(&sight.screen.version_id),
            w: board.w,
            h: board.h,
            board: checked.board,
            title: checked.title,
            path,
            why_not,
            findings: checked.findings,
            cant_tell: checked.cant_tell,
            remarks: checked.remarks,
        });
    }
    if !more.is_empty() {
        content.push(Block::text(format!("Not shown: {}", more.join(", "))));
    }
    Ok(LookResponse {
        content,
        details: LookDetails {
            boards,
            disk_trouble,
            more,
        },
    })
}

/// Writes down which screens were looked at: a round that ends says which ones
/// weren't. An answer never depends on it.
async fn remember(
    worker: &Worker,
    canvas_id: &str,
    sights: &[(Arc<Sight>, Vec<Finding>)],
    shots: &[Res<Seen>],
) {
    let seen = sights.iter().zip(shots).filter(|(_, shot)| shot.is_ok());
    let seen = seen.map(|((sight, _), _)| &sight.board);
    let seen: Vec<_> = seen
        .filter(|board| board.is_unseen())
        .filter_map(|board| Some((board.id.clone(), board.drawn_as()?.to_string())))
        .collect();
    if seen.is_empty() {
        return;
    }
    let mark = move |canvas: &mut Canvas| {
        canvas.looked_at(&seen);
        Ok(())
    };
    if let Err(refusal) = worker.on(canvas_id, mark).await {
        tracing::debug!(canvas = %canvas_id, "that it was looked at isn't kept: {refusal}");
    }
}

pub fn late<T>(answer: Option<Res<T>>) -> Res<T> {
    answer.unwrap_or_else(|| {
        Err(refuse(
            codes::BUSY,
            "it is still being drawn: ask for it again in a moment",
        ))
    })
}

pub struct Seen {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    /// Missing: it couldn't be written.
    pub path: Option<String>,
    pub measured: Option<Measured>,
    pub under: Vec<Option<Under>>,
}

/// A screen as a model can read it.
pub async fn picture(
    worker: &Worker,
    sight: &Sight,
    width: Option<u32>,
    points: &[(f64, f64)],
) -> Res<Seen> {
    let screen = &sight.screen;
    if let Source::Picture(sha) = &screen.version.source {
        let (sha, file) = (sha.clone(), sight.board.file.clone().unwrap_or_default());
        return worker
            .look(&screen.canvas_id, move |canvas| {
                let bytes = canvas.bytes(&sha)?;
                let path = canvas.dir.root().join("boards").join(file);
                Ok(Seen {
                    mime: kind::mime("", &bytes),
                    path: Some(path.display().to_string()),
                    bytes,
                    measured: None,
                    under: Vec::new(),
                })
            })
            .await;
    }
    let width = width.unwrap_or(legible(sight.board.w, sight.board.h));
    let drawn = worker.pictures.seen(&worker.store, screen, width, points);
    let drawn = drawn.await?;
    Ok(Seen {
        bytes: drawn.bytes,
        mime: "image/png",
        path: drawn.path.map(|path| path.display().to_string()),
        measured: drawn.measured,
        under: drawn.under,
    })
}

// ---- check ----

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckRequest {
    pub canvas_id: String,
    /// Missing: all of them, 40 in one call.
    #[serde(default)]
    pub boards: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CheckResponse {
    pub boards: Vec<Checked>,
    /// The screens were drawn and measured. false: of one of them at least
    /// only what the page itself tells was looked at, and its `why_not` says
    /// why.
    pub measured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// Screens left out, or still being drawn: name them in another call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
}

async fn check_boards(worker: Arc<Worker>, ask: CheckRequest) -> Res<CheckResponse> {
    worker.with_fonts(&ask.canvas_id).await?;
    let (boards, mut more) = worker
        .look(&ask.canvas_id, move |canvas| {
            let (boards, more) = pick(canvas, &ask.boards, CHECKED)?;
            let boards = boards.into_iter().map(|board| {
                let findings = check::of_page(canvas, &board.id)?;
                // A picture is what it is, and what has a trouble says it.
                let sight = Sight::of(canvas, board.clone()).ok();
                let page = sight.filter(|_| !board.is_picture());
                Ok((board, findings, page))
            });
            Ok((boards.collect::<Res<Vec<_>>>()?, more))
        })
        .await?;
    let works = boards.iter().filter_map(|(_, _, page)| {
        let (worker, screen) = (worker.clone(), page.as_ref()?.screen.clone());
        // The small picture: the table of the canvas shows it anyway.
        let width = widths(screen.version.w, screen.version.h)[0];
        Some(async move {
            let drawn = worker.pictures.seen(&worker.store, &screen, width, &[]);
            let measured = drawn.await?.measured;
            measured.map(Some).ok_or_else(|| {
                refuse(
                    codes::UNSUPPORTED,
                    "this page doesn't let itself be measured",
                )
            })
        })
    });
    let mut measured = in_time(works.collect::<Vec<_>>(), PATIENCE)
        .await
        .into_iter();
    let (mut checked, mut left) = (Vec::new(), Vec::new());
    for (board, findings, page) in boards {
        let measured = match page {
            None => Ok(None),
            Some(_) => match measured.next().flatten() {
                Some(measured) => measured,
                None => {
                    left.push(board.id);
                    continue;
                }
            },
        };
        checked.push(Checked::new(board.id, board.title, findings, measured));
    }
    left.append(&mut more);
    let why_not = checked.iter().find_map(|board| board.why_not.clone());
    Ok(CheckResponse {
        boards: checked,
        measured: why_not.is_none(),
        why_not,
        more: left,
    })
}

/// How a refusal reads to who asked for bytes: the codes the iii app knows.
pub fn as_media(refusal: Refusal) -> Refusal {
    let code = match refusal.code {
        codes::NOT_FOUND | codes::TOO_BIG | codes::UNSUPPORTED | codes::FORBIDDEN => refusal.code,
        codes::DROPPED => codes::NOT_FOUND,
        // Nothing draws it on this engine now.
        codes::OFFLINE | codes::BUSY => codes::UNSUPPORTED,
        code => code,
    };
    Refusal { code, ..refusal }
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::look",
        "Look at the screens",
        "Pictures of the screens as the person sees them, with what looks wrong in each. Look at every screen after you \
         draw it, and fix what you see before you go on. Each picture is a file on the engine's machine (`path`): open it.",
        look,
    );
    book.function(
        "canvas::check",
        "Check screens for what looks wrong",
        "What is wrong with the screens, without their pictures: what goes past the frame, words cut or too small, low \
         contrast, things too small to press, links that lead nowhere, what won't load, script errors.",
        check_boards,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_large_enough_to_read_and_no_larger() {
        assert_eq!(legible(390, 844), 780);
        assert_eq!(legible(820, 1_180), 820);
        assert_eq!(legible(1_920, 1_080), 1_600);
        assert_eq!(legible(3_840, 20_000), 1_600);
    }

    #[tokio::test]
    async fn what_takes_too_long_is_left_for_later() {
        let work = |ms: u64| async move {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            ms
        };
        let begun = std::time::Instant::now();
        let done = in_time([work(60_000), work(1), work(2)], Duration::from_millis(50)).await;
        assert_eq!(done, [None, Some(1), Some(2)]);
        assert!(begun.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn the_app_hears_only_codes_it_knows() {
        let media = |code| as_media(crate::error::refuse(code, "x")).code;
        assert_eq!(media(codes::DROPPED), codes::NOT_FOUND);
        assert_eq!(media(codes::OFFLINE), codes::UNSUPPORTED);
        assert_eq!(media(codes::TOO_BIG), codes::TOO_BIG);
    }
}
