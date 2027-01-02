//! What others save while this worker writes. A canvas is read, and its files
//! are in their places a moment later: whoever saves one of them in between
//! with their own tools isn't written over without a word.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use super::dir::{Theirs, parts_of};
use super::model::{Board, Scene, Seen, Shown};
use super::names::Rel;
use super::sync::board_place;
use super::{Canvas, lock, objects};
use crate::error::{Refusal, Res, codes};

/// The files of a canvas as they were last seen.
pub(super) struct Before {
    boards: Vec<Board>,
    files: BTreeMap<String, Seen>,
}

impl Before {
    fn board(&self, place: &Rel) -> Option<&Board> {
        let is =
            |board: &&Board| board.file.as_deref().and_then(board_place).as_ref() == Some(place);
        self.boards.iter().find(is)
    }

    /// The sha256 of one of them.
    pub fn sha(&self, place: &Rel) -> Option<&str> {
        let seen = match self.board(place) {
            Some(board) => board.seen.as_ref(),
            None => self.files.get(place.as_str()),
        };
        seen.map(|seen| seen.sha.as_str())
    }
}

/// A sweep goes over the same things day after day.
fn is_news(what: &Path) -> bool {
    static SAID: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
    lock(&SAID).insert(what.to_path_buf())
}

impl Canvas<'_> {
    pub(super) fn before(&self) -> Before {
        Before {
            boards: self.file.boards.clone(),
            files: self.file.files.clone(),
        }
    }

    /// Whether somebody saved it since. One too large to be a screen is none.
    pub(super) fn is_saved(&self, place: &Rel, before: &Before) -> Res<bool> {
        let now = match self.dir.read(place, super::MAX_FILE) {
            Err(refusal) if refusal.code == codes::TOO_BIG => return Ok(false),
            now => now?.map(|(bytes, _)| objects::sha256(&bytes)),
        };
        Ok(now.as_deref() != before.sha(place))
    }

    /// Keeps what somebody saved in the place of `ours` with the bytes of
    /// every version. With no room for it, they get their place back.
    pub(super) fn keep(&self, theirs: Theirs, ours: &str) -> Res<Vec<u8>> {
        let bytes = theirs.whole()?;
        match objects::put(&self.dir, &bytes) {
            Ok(_) => Ok(bytes),
            Err(refusal) => {
                self.give_back(theirs, ours)?;
                Err(refusal)
            }
        }
    }

    /// Gives a place back to who saved there.
    pub(super) fn give_back(&self, theirs: Theirs, ours: &str) -> Res<()> {
        for older in theirs.back(ours)? {
            objects::put(&self.dir, &older)?;
        }
        Ok(())
    }

    /// Takes a file away. What somebody saved there since is kept, and
    /// returned.
    pub(super) fn clear(&self, place: &Rel, seen: Option<&str>) -> Res<Option<Vec<u8>>> {
        let theirs = self.dir.take(place, seen)?;
        theirs.map(|theirs| self.keep(theirs, "")).transpose()
    }

    /// Goes through what a crash left in hand in a folder where people save
    /// too. How many of them went: one that can't be rescued stays, and holds
    /// up none of the others.
    pub(super) fn rescue(&self, folder: &str, before: i64) -> Res<usize> {
        let mut gone = 0;
        for half in self.dir.halves(folder, before)? {
            match self.rescue_one(folder, &half) {
                Ok(went) => gone += usize::from(went),
                Err(refusal) => self.stays(&format!("{folder}/{half}"), &refusal),
            }
        }
        Ok(gone)
    }

    /// What nobody else has is kept before it goes: a file with the bytes of
    /// every version, a folder under a name beside its place.
    fn rescue_one(&self, folder: &str, half: &str) -> Res<bool> {
        let (_, place) = parts_of(half);
        let stopped = format!("this worker was stopped as it wrote {place:?} in {folder:?}");
        // Beside the folders there is one file of theirs.
        let is_ours = folder.is_empty() && !["", "agreed.md"].contains(&place);
        match self.dir.half_left(folder, half)? {
            _ if is_ours => {}
            Some(bytes) => {
                let sha = objects::sha256(&bytes);
                if !objects::has(&self.dir, &sha)? {
                    objects::put(&self.dir, &bytes)?;
                    let (shelf, rest) = sha.split_at(2);
                    tracing::warn!(
                        canvas = %self.id,
                        "{stopped}: what was there, or was to be, is kept in objects/{shelf}/{rest}"
                    );
                }
            }
            None => {
                if let Some(found) = self.dir.leave_beside(folder, half)? {
                    tracing::warn!(
                        canvas = %self.id,
                        "{stopped}: what was there can't be kept with the versions, and is {found} now"
                    );
                    return Ok(false);
                }
                // A link: what it leads to is where it was.
            }
        }
        self.dir.remove_half(folder, half)
    }

    /// Something a sweep leaves for the next one. It is said once.
    pub(super) fn stays(&self, what: &str, refusal: &Refusal) {
        if is_news(&self.dir.root().join(what)) {
            tracing::warn!(
                canvas = %self.id,
                "a crash of this worker left {what:?}, and it stays there for now: {}",
                refusal.message
            );
        }
    }

    /// What somebody saved as a screen of `was` is how that screen was: a
    /// round that goes over it can be undone.
    pub(super) fn was_saved(
        &mut self,
        was: &mut Scene,
        before: &Before,
        place: &Rel,
        bytes: &[u8],
    ) -> Res<()> {
        let Some(board) = before.board(place) else {
            return Ok(());
        };
        let mut board = board.clone();
        let sha = objects::put(&self.dir, bytes)?;
        // With the files it was saved beside, and not the ones that are there
        // by now.
        let files = before.files.iter();
        let mut files: HashMap<_, _> = files
            .map(|(place, seen)| (place.clone(), Some(seen.sha.clone())))
            .collect();
        let version = match board.is_picture() {
            true => self.read_picture(&mut board, &sha),
            false => self.read_page(&mut board, &sha, &mut files),
        };
        // No screen can be made of it: its bytes are kept all the same.
        let Ok(version) = version else {
            return Ok(());
        };
        board.ink = Some(version.ink());
        board.version = Some(objects::put(&self.dir, &version.json())?);
        if let Some(shown) = was.boards.iter_mut().find(|shown| shown.id == board.id) {
            *shown = Shown::from(&board);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_stays_is_said_once() {
        let half = Path::new("/a canvas/boards/.half-1-cart.html");
        assert!(is_news(half));
        assert!(!is_news(half));
        assert!(is_news(Path::new(
            "/another canvas/boards/.half-1-cart.html"
        )));
    }
}
