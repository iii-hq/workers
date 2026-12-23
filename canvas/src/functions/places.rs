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
use crate::error::{Res, codes, refuse};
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

/// A picture for each note, and what is under it, by the note's id. Notes
/// never wait for pictures: where there is none, the words say why.
pub async fn of(
    worker: &Arc<Worker>,
    sights: Vec<Sight>,
    notes: &[NoteView],
) -> (Vec<Block>, HashMap<String, Under>) {
    let works = sights.into_iter().map(|sight| {
        let on: Vec<NoteView> = notes
            .iter()
            .filter(|note| note.board.as_ref() == Some(&sight.board.id))
            .cloned()
            .collect();
        let worker = worker.clone();
        async move {
            let made = board(&worker, sight, &on).await;
            (on, made)
        }
    });
    let works: Vec<_> = works.collect();
    let mut pictures: HashMap<String, Res<(&'static str, Vec<u8>)>> = HashMap::new();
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
    let mut blocks = Vec::new();
    let mut whole: Vec<&str> = Vec::new();
    let mut shown = 0;
    for note in notes {
        let Some(board) = note.board.as_deref() else {
            continue;
        };
        if point(note).is_none() {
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
        let title = note.board_title.as_deref().unwrap_or(board);
        match picture {
            Ok(_) if shown == MOST => blocks.push(Block::text(format!(
                "Note {}: no picture here, there are {MOST} already. See {title} with canvas::look.",
                note.n
            ))),
            Ok((mime, bytes)) => {
                shown += 1;
                blocks.push(Block::text(match point(note) {
                    Some(_) => format!("Note {}, on {title}: it points at the pink ring.", note.n),
                    None => format!("Note {}: {title}, all of it.", note.n),
                }));
                blocks.push(Block::image(mime, STANDARD.encode(bytes)));
            }
            Err(refusal) => blocks.push(Block::text(format!(
                "Note {}: no picture of {title}: {}",
                note.n, refusal.message
            ))),
        }
    }
    (blocks, under)
}

struct Place {
    picture: Res<(&'static str, Vec<u8>)>,
    under: Option<Under>,
}

/// The places of one screen, in the order of its notes.
async fn board(worker: &Arc<Worker>, sight: Sight, notes: &[NoteView]) -> Res<Vec<Place>> {
    let points: Vec<(f64, f64)> = notes.iter().filter_map(point).collect();
    let Seen {
        bytes, mime, under, ..
    } = picture(worker, &sight, None, &points).await?;
    let size = (sight.board.w, sight.board.h);
    let at: Vec<Option<(f64, f64)>> = notes.iter().map(point).collect();
    let cut = move || {
        let mut under = under.into_iter();
        let open = match points.is_empty() {
            true => None,
            false => Some(Picture::open(&bytes)),
        };
        let place = |at: Option<(f64, f64)>| match (at, &open) {
            (Some(at), Some(open)) => Place {
                picture: match open {
                    Ok(open) => open.around(at, size).map(|bytes| ("image/png", bytes)),
                    Err(refusal) => Err(refusal.clone()),
                },
                under: under.next().flatten(),
            },
            _ => Place {
                picture: Ok((mime, bytes.clone())),
                under: None,
            },
        };
        at.into_iter().map(place).collect()
    };
    tokio::task::spawn_blocking(cut)
        .await
        .map_err(|error| refuse(codes::BROKEN, format!("this picture can't be cut: {error}")))
}
