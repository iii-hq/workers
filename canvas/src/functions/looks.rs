//! Seeing the screens, and what looks wrong with them.

use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Book;
use super::notes::Block;
use super::view::{short, widths};
use crate::check::{self, Checked, Finding};
use crate::error::{Refusal, Res, bad, codes};
use crate::folder::Canvas;
use crate::folder::model::Board;
use crate::page::kind;
use crate::page::version::{Source, Version};
use crate::worker::Worker;

/// Screens in one look: each is a picture a model has to read.
const AT_ONCE: usize = 6;
/// Screens in one check.
const CHECKED: usize = 40;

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
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LookResponse {
    /// For each screen its name with what looks wrong, then its picture.
    pub content: Vec<Block>,
    pub details: LookDetails,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LookDetails {
    pub boards: Vec<Looked>,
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

struct Sight {
    board: Board,
    version_id: String,
    version: Version,
    findings: Vec<Finding>,
}

async fn look(worker: Arc<Worker>, ask: LookRequest) -> Res<LookResponse> {
    // A picture with the wrong letters would be judged for them.
    worker.with_fonts(&ask.canvas_id).await?;
    let named = ask.boards.clone();
    let (sights, more) = worker
        .on(&ask.canvas_id, move |canvas| {
            let (boards, more) = pick(canvas, &named, AT_ONCE)?;
            let mut sights = Vec::new();
            for board in boards {
                let Some(id) = board.version.clone() else {
                    let why = board
                        .trouble
                        .clone()
                        .unwrap_or("it isn't drawn yet".to_string());
                    return Err(bad(format!("{}: {why}", board.id)));
                };
                sights.push(Sight {
                    findings: check::of_page(canvas, &board.id)?,
                    version: canvas.version(&id)?,
                    version_id: id,
                    board,
                });
            }
            Ok((sights, more))
        })
        .await?;
    if sights.is_empty() {
        return Err(bad("nothing is drawn yet"));
    }
    let shots = sights.iter().map(|sight| picture(&worker, &ask, sight));
    let shots: Vec<Res<Seen>> = futures_util::future::join_all(shots).await;
    if let Some(Err(first)) = shots.iter().find(|_| shots.iter().all(Res::is_err)) {
        return Err(first.clone());
    }
    let (mut content, mut boards) = (Vec::new(), Vec::new());
    for (sight, shot) in sights.into_iter().zip(shots) {
        let Sight {
            board,
            version_id,
            findings,
            ..
        } = sight;
        let mut said = format!("{} ({}), {} by {}", board.title, board.id, board.w, board.h);
        for finding in &findings {
            said.push_str(&format!("\n- {}", finding.detail));
        }
        let (path, why_not) = match shot {
            Ok(seen) => {
                content.push(Block::text(said));
                content.push(Block::image(seen.mime, STANDARD.encode(seen.bytes)));
                (Some(seen.path), None)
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
            board: board.id,
            title: board.title,
            version: short(&version_id),
            w: board.w,
            h: board.h,
            path,
            why_not,
            findings,
        });
    }
    if !more.is_empty() {
        content.push(Block::text(format!("Not shown: {}", more.join(", "))));
    }
    Ok(LookResponse {
        content,
        details: LookDetails { boards, more },
    })
}

struct Seen {
    bytes: Vec<u8>,
    mime: &'static str,
    path: String,
}

async fn picture(worker: &Worker, ask: &LookRequest, sight: &Sight) -> Res<Seen> {
    if let Source::Picture(sha) = &sight.version.source {
        let (sha, file) = (sha.clone(), sight.board.file.clone().unwrap_or_default());
        return worker
            .on(&ask.canvas_id, move |canvas| {
                let bytes = canvas.bytes(&sha)?;
                Ok(Seen {
                    mime: kind::mime("", &bytes),
                    path: canvas
                        .dir
                        .root()
                        .join("boards")
                        .join(file)
                        .display()
                        .to_string(),
                    bytes,
                })
            })
            .await;
    }
    let width = ask.width.unwrap_or(legible(sight.board.w, sight.board.h));
    let shot = worker.pictures.shot(
        &worker.store,
        &ask.canvas_id,
        &sight.version_id,
        &sight.version,
        width,
    );
    let (bytes, path) = shot.await?;
    Ok(Seen {
        bytes,
        mime: "image/png",
        path: path.display().to_string(),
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
    /// The screens were drawn and measured. false: only what the pages
    /// themselves tell was looked at, and `why_not` says why.
    pub measured: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why_not: Option<String>,
    /// Screens left out: name them in another call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<String>,
}

async fn check_boards(worker: Arc<Worker>, ask: CheckRequest) -> Res<CheckResponse> {
    worker.with_fonts(&ask.canvas_id).await?;
    let look = move |canvas: &mut Canvas| {
        let (boards, more) = pick(canvas, &ask.boards, CHECKED)?;
        let checked = boards.into_iter().map(|board| {
            let findings = check::of_page(canvas, &board.id)?;
            Ok(Checked::new(board.id, board.title, findings))
        });
        Ok(CheckResponse {
            boards: checked.collect::<Res<_>>()?,
            measured: false,
            why_not: Some("this version doesn't measure the screens yet".to_string()),
            more,
        })
    };
    worker.on(&ask.canvas_id, look).await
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
         draw it, and fix what you see before you go on. Each picture is also a file on the engine's machine (`path`).",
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

    #[test]
    fn the_app_hears_only_codes_it_knows() {
        let media = |code| as_media(crate::error::refuse(code, "x")).code;
        assert_eq!(media(codes::DROPPED), codes::NOT_FOUND);
        assert_eq!(media(codes::OFFLINE), codes::UNSUPPORTED);
        assert_eq!(media(codes::TOO_BIG), codes::TOO_BIG);
    }
}
