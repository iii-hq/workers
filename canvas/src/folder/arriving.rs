//! A canvas that comes from elsewhere is made beside the library, and moved
//! into it, or over the one that came before it, only when it is whole.

use std::sync::MutexGuard;

use serde::Deserialize;

use super::dir::Dir;
use super::model::{Board, Came, CanvasFile, Scene, Shown};
use super::names::Rel;
use super::sync::board_place;
use super::{CANVAS, Canvas, Event, MAX_JSON, Store, What, json, lock, objects, rel, rounds};
use crate::error::{Res, codes, disk, refuse};
use crate::held::{HALF, Held};

/// The packages of one canvas whose ids are remembered. An older one is told
/// by its number.
const PACKAGES: usize = 200;

/// A canvas in a folder that nobody lists. It goes away by itself, now or when
/// the worker starts again, unless it is moved in.
pub(crate) struct Staged<'a> {
    pub canvas: Canvas<'a>,
    moved: bool,
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if !self.moved {
            let _ = std::fs::remove_dir_all(self.canvas.dir.root());
        }
    }
}

impl Store {
    /// Holds any other arrival until it is dropped.
    pub(crate) fn alone(&self) -> MutexGuard<'_, ()> {
        lock(&self.arriving)
    }

    pub(crate) fn stage(&self) -> Res<Staged<'_>> {
        let folder = format!("{HALF}{}", uuid::Uuid::new_v4().simple());
        let path = self.folder().join(&folder);
        std::fs::create_dir(&path).map_err(disk("the folder of the canvases"))?;
        let now = self.now();
        let file = CanvasFile {
            created_at: now,
            updated_at: now,
            ..CanvasFile::default()
        };
        let shelves = (&self.facts, &self.sizes);
        let canvas = Canvas::new(folder, Dir::new(path), file, shelves, now);
        Ok(Staged {
            canvas,
            moved: false,
        })
    }

    /// Gives it a name in the library. Its id.
    pub(crate) fn move_in(&self, mut staged: Staged) -> Res<String> {
        let canvas = &mut staged.canvas;
        canvas.changed(What::Canvas);
        canvas.save()?;
        let library = Held::at(self.folder()).map_err(disk("the folder of the canvases"))?;
        let id = loop {
            let id = self.free_id(&canvas.file.title);
            match library.rename_new(&canvas.id, &id) {
                Ok(()) => break id,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(disk(&id)(error)),
            }
        };
        canvas.dir = Dir::new(self.folder_of(&id));
        canvas.id.clone_from(&id);
        self.leave(canvas);
        staged.moved = true;
        self.tell(vec![Event::Changed {
            canvas_id: id.clone(),
            round: None,
            what: What::Canvas,
        }]);
        Ok(id)
    }

    /// The canvas here that came from this key under this name, and how far it
    /// is. The one that went on, when an earlier copy stayed as it was.
    pub(crate) fn came_from(&self, key: &str, canvas: &str) -> Res<Option<(String, Came)>> {
        #[derive(Deserialize)]
        struct Only {
            came: Option<Came>,
        }
        let mut found: Option<(String, Came)> = None;
        for id in self.ids()? {
            let Some(dir) = self.root.folder(&id) else {
                continue;
            };
            let read = dir.read(&rel(CANVAS), MAX_JSON)?;
            let came = read
                .and_then(|(bytes, _)| serde_json::from_slice::<Only>(&bytes).ok())
                .and_then(|only| only.came)
                .filter(|came| came.key == key && came.canvas == canvas);
            if let Some(came) = came
                && found.as_ref().is_none_or(|(_, last)| last.nth < came.nth)
            {
                found = Some((id, came));
            }
        }
        Ok(found)
    }

    /// The bytes of the canvases' versions, whoever has them open: what is in
    /// them never changes.
    pub(crate) fn files_of(&self, id: &str) -> Option<Dir> {
        self.root.folder(id)
    }
}

impl Came {
    /// What it is once `next` went over it.
    fn then(mut self, next: Self) -> Self {
        self.packages.extend(next.packages);
        let many = self.packages.len().saturating_sub(PACKAGES);
        self.packages.drain(..many);
        self.rounds.extend(next.rounds);
        Self {
            packages: self.packages,
            rounds: self.rounds,
            ..next
        }
    }
}

impl Canvas<'_> {
    /// Puts screens where there is none of theirs: `files` has the names of
    /// their files, for the links from one to another.
    pub(crate) fn put_on(&mut self, scene: &Scene, files: &[Option<String>]) -> Res<()> {
        for (shown, file) in scene.boards.iter().zip(files) {
            let is_here = |board: &Board| board.id == shown.id || board.file == *file;
            if file.is_some() && !self.file.boards.iter().any(is_here) {
                self.file.boards.push(Board {
                    file: file.clone(),
                    version: None,
                    ink: None,
                    ..Board::from(shown)
                });
            }
        }
        let versions = self.versions_of(&scene.boards)?;
        self.show(scene, &versions, true).map(drop)
    }

    /// Where the file of a screen is.
    pub(crate) fn place_of(&self, board: &Board) -> Option<Rel> {
        board.file.as_deref().and_then(board_place)
    }

    /// The files of the screens, in their order.
    fn files(&self) -> Vec<Option<String>> {
        let boards = self.file.boards.iter();
        boards.map(|board| board.file.clone()).collect()
    }

    /// Whether something was drawn or settled here since it came: then it
    /// isn't only the other engine's any more. Notes that wait to be sent
    /// aren't that, nor are where a screen stands and what it is called.
    pub(crate) fn went_its_own_way(&self) -> Res<bool> {
        let Some(came) = &self.file.came else {
            return Ok(true);
        };
        for n in self.round_numbers()? {
            if came.rounds.get(&n) != Some(&self.round_sha(n)?) {
                return Ok(true);
            }
        }
        Ok(objects::sha256(self.agreed()?.as_bytes()) != came.agreed)
    }

    /// The sha256 of a round's file.
    pub(crate) fn round_sha(&self, n: u32) -> Res<String> {
        let read = self.dir.read(&rounds::place(n), MAX_JSON)?;
        Ok(read.map_or_else(String::new, |(bytes, _)| objects::sha256(&bytes)))
    }

    /// Becomes what `staged` is, and keeps what is only this engine's: its
    /// notes, its project, its tags, what was seen. The rounds it hadn't, or
    /// that said something else.
    pub(crate) fn follow(&mut self, staged: &Canvas) -> Res<Vec<u32>> {
        let came = staged.file.came.clone();
        let (Some(came), Some(was)) = (came, self.file.came.clone()) else {
            return Err(refuse(codes::PACKAGE, "this canvas came from nowhere"));
        };
        // Before anything that draws with them. Without the rest nobody asks
        // for them, and the next sweep takes them.
        for (sha, _) in objects::all(&staged.dir)? {
            if !objects::has(&self.dir, &sha)?
                && let Some(bytes) = objects::get(&staged.dir, &sha)?
            {
                objects::put(&self.dir, &bytes)?;
            }
        }
        let scene = Scene {
            boards: staged.file.boards.iter().map(Shown::from).collect(),
            sections: staged.file.sections.clone(),
        };
        self.put_on(&scene, &staged.files())?;
        let (before, now) = (self.agreed()?, staged.agreed()?);
        if before != now {
            self.agree(&before, &now)?;
        }
        let mut news = staged.round_numbers()?;
        news.retain(|n| was.rounds.get(n) != came.rounds.get(n));
        for n in &news {
            let round = staged.read_round(*n)?;
            self.dir.write(&rounds::place(*n), &json(&round))?;
            // It may be open here since this canvas was.
            self.rounds.remove(n);
            self.replies_went(&round.notes, round.created_at)?;
            self.file.last_round = self.file.last_round.max(*n);
        }
        if self.file.title == was.title {
            self.file.title.clone_from(&came.title);
        }
        self.file.came = Some(was.then(came));
        self.changed(What::Round);
        Ok(news)
    }
}
