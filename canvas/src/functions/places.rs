//! What the notes point at: a picture of each place, and the element there.

use std::collections::HashMap;
use std::sync::Arc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::block::Block;
use super::looks::{PATIENCE, Seen, Sight, in_time, late, picture};
use super::view::NoteView;
use crate::check::measured::Under;
use crate::crop::Picture;
use crate::error::{Res, codes};
use crate::folder::Canvas;
use crate::worker::Worker;

/// Pictures in one answer: each is one a model has to read.
const MOST: usize = 12;

fn point(note: &NoteView) -> Option<(f64, f64)> {
    Some((note.x?, note.y?))
}

/// The screens the notes are on, as they are now.
pub fn sights<'a>(canvas: &Canvas, notes: impl Iterator<Item = &'a NoteView>) -> Vec<Sight> {
    let mut sights: Vec<Sight> = Vec::new();
    for id in notes.filter_map(|note| note.board.as_deref()) {
        let had = sights.iter().any(|sight| sight.board.id == id);
        let board = canvas.board(id).ok().filter(|_| !had);
        // One that was taken off or can't be shown has no picture.
        sights.extend(board.and_then(|board| Sight::of(canvas, board.clone()).ok()));
    }
    sights
}

/// What there is at the places of the notes, by the id of each note.
#[derive(Default)]
pub struct Places {
    pub under: HashMap<String, Under>,
    /// Where each picture is, when they aren't in the blocks.
    pub files: HashMap<String, String>,
    /// The pictures, or why there is none.
    pub blocks: Vec<Block>,
}

/// A picture for each note, and what is under it. Notes never wait for
/// pictures: where there is none, the words say why. `inside`: they go in the
/// answer; else each is a file on this machine.
pub async fn of(
    worker: &Arc<Worker>,
    sights: Vec<Sight>,
    notes: &[NoteView],
    inside: bool,
) -> Places {
    let works = sights.into_iter().map(|sight| {
        let on: Vec<NoteView> = notes
            .iter()
            .filter(|note| note.board.as_ref() == Some(&sight.board.id))
            .cloned()
            .collect();
        let worker = worker.clone();
        async move {
            let made = board(&worker, sight, &on, inside).await;
            (on, made)
        }
    });
    let works: Vec<_> = works.collect();
    let mut pictures: HashMap<String, Res<Shot>> = HashMap::new();
    let mut under = HashMap::new();
    let mut late_ones = false;
    for done in in_time(works, PATIENCE).await {
        let Some((on, made)) = done else {
            late_ones = true;
            continue;
        };
        match made {
            Ok(made) => {
                for (note, place) in on.iter().zip(made) {
                    pictures.insert(note.id.clone(), place.picture);
                    under.extend(place.under.map(|under| (note.id.clone(), under)));
                }
            }
            Err(refusal) => {
                for note in on {
                    pictures.insert(note.id, Err(refusal.clone()));
                }
            }
        }
    }
    let (mut blocks, mut files) = (Vec::new(), HashMap::new());
    let mut whole: Vec<&str> = Vec::new();
    let mut shown = 0;
    for note in notes {
        let Some(board) = note.board.as_deref() else {
            continue;
        };
        if inside && point(note).is_none() {
            // The screen itself: once is enough.
            if whole.contains(&board) {
                continue;
            }
            whole.push(board);
        }
        let picture = match pictures.remove(&note.id) {
            Some(picture) => picture,
            None if late_ones && note.board_title.is_some() => late(None),
            None => continue,
        };
        match picture {
            Ok(Shot::Bytes(..)) if shown == MOST => blocks.push(Block::text(format!(
                "Note {}: no picture here, there are {MOST} already. See {board} with canvas::look.",
                note.n
            ))),
            Ok(Shot::File(path)) => {
                files.insert(note.id.clone(), path);
            }
            Ok(Shot::Bytes(mime, bytes)) => {
                shown += 1;
                blocks.push(Block::text(match point(note) {
                    Some(_) => format!("Note {}, on {board}: it points at the pink ring.", note.n),
                    None => format!("Note {}: {board}, all of it.", note.n),
                }));
                blocks.push(Block::image(mime, STANDARD.encode(bytes)));
            }
            Err(refusal) => blocks.push(Block::text(format!(
                "Note {}: no picture of {board}: {}",
                note.n, refusal.message
            ))),
        }
    }
    Places {
        under,
        files,
        blocks,
    }
}

enum Shot {
    Bytes(&'static str, Vec<u8>),
    File(String),
}

struct Place {
    picture: Res<Shot>,
    under: Option<Under>,
}

/// The places of one screen, in the order of its notes.
async fn board(
    worker: &Arc<Worker>,
    sight: Sight,
    notes: &[NoteView],
    inside: bool,
) -> Res<Vec<Place>> {
    let points: Vec<(f64, f64)> = notes.iter().filter_map(point).collect();
    let Seen {
        bytes,
        mime,
        path,
        under,
        ..
    } = picture(worker, &sight, None, &points).await?;
    let size = (sight.board.w, sight.board.h);
    let at: Vec<Option<(f64, f64)>> = notes.iter().map(point).collect();
    let version = sight.screen.version_id.clone();
    let cut = move |canvas: &mut Canvas| {
        let mut under = under.into_iter();
        let open = match points.is_empty() {
            true => None,
            false => Some(Picture::open(&bytes)),
        };
        let mut place = |at: Option<(f64, f64)>| match (at, &open) {
            (Some(at), Some(open)) => Place {
                picture: match open {
                    Ok(open) => open.around(at, size).and_then(|bytes| match inside {
                        true => Ok(Shot::Bytes("image/png", bytes)),
                        false => match keep(canvas, &version, at, &bytes) {
                            // The disk takes nothing: here it is.
                            Err(refusal) if refusal.code == codes::DISK => {
                                Ok(Shot::Bytes("image/png", bytes))
                            }
                            kept => kept.map(Shot::File),
                        },
                    }),
                    Err(refusal) => Err(refusal.clone()),
                },
                under: under.next().flatten(),
            },
            _ => Place {
                picture: Ok(match &path {
                    Some(path) if !inside => Shot::File(path.clone()),
                    _ => Shot::Bytes(mime, bytes.clone()),
                }),
                under: None,
            },
        };
        Ok(at.into_iter().map(&mut place).collect())
    };
    worker.look(&sight.screen.canvas_id, cut).await
}

/// The picture of a place, beside those of its screen: it goes when they do.
fn keep(canvas: &Canvas, version: &str, (x, y): (f64, f64), bytes: &[u8]) -> Res<String> {
    let part = |at: f64| (at * 10_000.0).round();
    let name = format!("shots/{version}-at-{}-{}.png", part(x), part(y));
    let name = crate::folder::rel(&name);
    canvas.dir.write(&name, bytes)?;
    Ok(canvas.dir.root().join(name.as_str()).display().to_string())
}
