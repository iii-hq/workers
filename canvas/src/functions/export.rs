//! Taking screens somewhere else.

use std::path::PathBuf;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::disk::outside;
use super::view::{self, FileOf, FileRef};
use super::{Book, FILE};
use crate::caller::Caller;
use crate::error::{Res, bad, codes, refuse};
use crate::export::{Item, chosen as chosen_folder, folder, write_out, zip};
use crate::folder::Canvas;
use crate::folder::model::{Board, Shown};
use crate::folder::names::slug;
use crate::pictures::Screen;
use crate::worker::Worker;

/// Pictures made in one call.
const PICTURES: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum As {
    /// A picture of each screen, at twice its size.
    Png,
    /// Each screen as one file, with everything it uses in it.
    Html,
    /// `boards/` and `assets/` as the canvas has them, for a repository.
    Folder,
    /// Every screen as one file each, with agreed.md, in one archive.
    Zip,
}

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportRequest {
    pub canvas_id: String,
    #[serde(rename = "as")]
    pub kind: As,
    /// Missing: every screen that is drawn.
    #[serde(default)]
    pub boards: Vec<String>,
    /// A folder on the engine's machine, by its full path, with no link on the
    /// way; made if it isn't there. Missing: the one of the settings for `folder`; for the others
    /// nothing is written, and each `file` is there to fetch.
    #[serde(default)]
    pub to: Option<String>,
    /// Writes over files that somebody else wrote or changed there.
    #[serde(default)]
    pub replace: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ExportResponse {
    /// Where they were written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    pub files: Vec<Exported>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Exported {
    /// What to call it: "payment.png".
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    /// For `iii.clipboard.writeFile`, `iii.share` and `iii.saveFile`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<FileRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
}

struct Chosen {
    title: String,
    boards: Vec<Board>,
}

fn choose(canvas: &Canvas, named: &[String]) -> Res<Chosen> {
    let boards: Vec<Board> = match named.is_empty() {
        true => canvas
            .file
            .boards
            .iter()
            .filter(|board| board.version.is_some())
            .cloned()
            .collect(),
        false => named
            .iter()
            .map(|id| canvas.board(id).cloned())
            .collect::<Res<_>>()?,
    };
    if let Some(board) = boards.iter().find(|board| board.version.is_none()) {
        return Err(bad(format!("{} isn't drawn yet", board.id)));
    }
    if boards.is_empty() {
        return Err(bad(
            "nothing is drawn yet: canvas::board::write draws a screen",
        ));
    }
    Ok(Chosen {
        title: canvas.file.title.clone(),
        boards,
    })
}

/// How the iii app fetches one.
fn refer(canvas_id: &str, board: &Board, kind: As) -> Exported {
    let shown = Shown::from(board);
    let still = || {
        let file = board.file.clone().unwrap_or_default();
        let ext = file
            .rsplit_once('.')
            .map_or("png", |(_, ext)| ext)
            .to_ascii_lowercase();
        let mime = if ext == "jpg" {
            "image/jpeg".to_string()
        } else {
            format!("image/{ext}")
        };
        (ext, mime)
    };
    let largest = view::pictures(canvas_id, &shown)
        .pop()
        .map(|picture| FileRef {
            function: picture.function,
            payload: picture.payload,
            key: picture.key,
        });
    let (file, ext, mime) = match (kind, board.is_picture()) {
        (_, true) => {
            let (ext, mime) = still();
            (largest, ext, mime)
        }
        (As::Png, false) => (largest, "png".to_string(), "image/png".to_string()),
        (_, false) => (
            view::page(canvas_id, &shown),
            "html".to_string(),
            "text/html".to_string(),
        ),
    };
    Exported {
        name: format!("{}.{ext}", board.id),
        board: Some(board.id.clone()),
        file,
        mime: Some(mime),
    }
}

/// An agent that is held to folders writes in them, and nowhere else.
async fn allowed(worker: &Arc<Worker>, to: PathBuf) -> Res<PathBuf> {
    let Some(session) = Caller::now().session() else {
        return Ok(to);
    };
    for folder in worker.agents.held_to(&session).await? {
        let inside = folder
            .canonicalize()
            .is_ok_and(|folder| to.starts_with(folder));
        if !inside {
            let instead = "choose one in it, or let the person export";
            return Err(outside(&to.display().to_string(), &folder, instead));
        }
    }
    Ok(to)
}

async fn export(worker: Arc<Worker>, ask: ExportRequest) -> Res<ExportResponse> {
    worker.with_fonts(&ask.canvas_id).await?;
    let id = ask.canvas_id.clone();
    let named = ask.boards.clone();
    let chosen = worker
        .look(&id, move |canvas| choose(canvas, &named))
        .await?;
    let to = match (&ask.to, ask.kind) {
        (Some(to), _) => Some(allowed(&worker, folder(to)?).await?),
        (None, As::Folder) => {
            let Some(root) = worker.settings().exports_folder else {
                return Err(bad(
                    "say in `to` which folder, or choose one in the settings",
                ));
            };
            let name = slug(&chosen.title, "canvas", 48);
            Some(chosen_folder(&root).join(name))
        }
        _ => None,
    };
    let mut files: Vec<Exported> = Vec::new();
    let mut items: Vec<Item> = Vec::new();
    match ask.kind {
        As::Png | As::Html => {
            files.extend(
                chosen
                    .boards
                    .iter()
                    .map(|board| refer(&id, board, ask.kind)),
            );
            if to.is_some() {
                items = pages(&worker, &id, &chosen.boards, ask.kind).await?;
            }
        }
        As::Folder => {
            let boards: Vec<String> = chosen.boards.iter().map(|board| board.id.clone()).collect();
            items = worker
                .look(&id, move |canvas| all_files(canvas, &boards))
                .await?;
            files.extend(items.iter().map(|item| Exported {
                name: item.name.clone(),
                board: None,
                file: None,
                mime: None,
            }));
        }
        As::Zip => {
            let title = slug(&chosen.title, "canvas", 48);
            let boards = chosen.boards;
            let write = to.is_some();
            let (bytes, kept) = worker
                .on(&id, move |canvas| {
                    let mut items = boards
                        .iter()
                        .map(|board| canvas.as_one_file(&board.id))
                        .collect::<Res<Vec<_>>>()?;
                    items.extend(agreed(canvas)?);
                    let bytes = zip(&items)?;
                    let kept = match write {
                        true => None,
                        false => Some(canvas.keep_export(&bytes)?),
                    };
                    Ok((bytes, kept))
                })
                .await?;
            let name = format!("{title}.zip");
            files.push(Exported {
                name: name.clone(),
                board: None,
                file: kept.map(|kept| FileRef {
                    function: FILE.to_string(),
                    key: kept.trim_end_matches(".zip").to_string(),
                    payload: FileOf {
                        canvas_id: id.clone(),
                        export: Some(kept),
                        ..FileOf::default()
                    },
                }),
                mime: Some("application/zip".to_string()),
            });
            if write {
                items.push(Item { name, bytes });
            }
        }
    }
    let folder = match to {
        Some(to) => {
            let there = to.display().to_string();
            let write = move |store: &crate::folder::Store| {
                write_out(&to, store.folder(), &id, &items, ask.replace)
            };
            worker.off_thread(write).await?;
            Some(there)
        }
        None => None,
    };
    Ok(ExportResponse { folder, files })
}

fn agreed(canvas: &Canvas) -> Res<Option<Item>> {
    let text = canvas.agreed()?;
    Ok((!text.is_empty()).then(|| Item {
        name: "agreed.md".to_string(),
        bytes: text.into_bytes(),
    }))
}

fn all_files(canvas: &mut Canvas, boards: &[String]) -> Res<Vec<Item>> {
    let mut items: Vec<Item> = Vec::new();
    for id in boards {
        for item in canvas.as_files(id)? {
            // Several screens use the same picture.
            if !items.iter().any(|known| known.name == item.name) {
                items.push(item);
            }
        }
    }
    items.extend(agreed(canvas)?);
    Ok(items)
}

/// Each screen as one file.
async fn pages(worker: &Arc<Worker>, id: &str, boards: &[Board], kind: As) -> Res<Vec<Item>> {
    if kind == As::Png && boards.len() > PICTURES {
        return Err(refuse(
            codes::TOO_BIG,
            format!(
                "at most {PICTURES} pictures are written at once: name the screens in `boards`"
            ),
        ));
    }
    let mut items = Vec::new();
    for board in boards {
        let name = board.id.clone();
        if kind == As::Html || board.is_picture() {
            items.push(
                worker
                    .look(id, move |canvas| canvas.as_one_file(&name))
                    .await?,
            );
            continue;
        }
        let version_id = board.version.clone().unwrap_or_default();
        let of = version_id.clone();
        let version = worker.look(id, move |canvas| canvas.version(&of)).await?;
        let width = view::widths(version.w, version.h).pop().unwrap_or(780);
        let screen = Screen {
            canvas_id: id.to_string(),
            version_id,
            version,
        };
        let shot = worker.pictures.shot(&worker.store, &screen, width);
        items.push(Item {
            name: format!("{name}.png"),
            bytes: shot.await?,
        });
    }
    Ok(items)
}

pub fn write_down(book: &mut impl Book) {
    book.function(
        "canvas::export",
        "Save screens as files",
        "Screens as pictures, as pages of one file each, as a folder for a repository, or in one archive. With `to` they \
         are written on the engine's machine; a file somebody changed there is never written over unless `replace`.",
        export,
    );
}
