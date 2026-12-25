//! A canvas that comes from elsewhere is made beside the library, and moved
//! into it, or over the one that came before it, only when it is whole.

use std::collections::BTreeSet;
use std::sync::MutexGuard;

use serde::Deserialize;

use super::dir::Dir;
use super::model::{Board, Came, CanvasFile, Scene, Shown};
use super::names::Rel;
use super::sync::{board_place, is_board_name};
use super::{CANVAS, Canvas, Event, MAX_FILE, MAX_JSON, Store, What};
use super::{json, lock, objects, rel, rounds};
use crate::error::{Res, codes, disk, refuse};
use crate::held::{HALF, Held};

/// The packages of one canvas whose ids are remembered. An older one is told
/// by its number.
pub(super) const PACKAGES: usize = 200;

/// Where, in the folder of a canvas, what brings it up to date waits until all
/// of it is in its place. No folder of a person's has this name.
const ARRIVING: &str = ".arriving";

fn arriving(canvas: &Dir) -> Option<Dir> {
    let path = canvas.root().join(ARRIVING);
    let is_there = std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir());
    is_there.then(|| Dir::new(path))
}

/// A canvas in a folder that nobody lists. It goes away by itself, now or when
/// the worker starts again, unless it is moved in.
pub(crate) struct Staged<'a> {
    pub canvas: Canvas<'a>,
    moved: bool,
}

impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if !self.moved {
            remove_all(&self.canvas.dir);
        }
    }
}

/// Nothing arrives, and nothing that arrived is deleted, but by whoever has
/// this. It is asked for before a canvas is opened, never after.
pub(crate) struct Alone<'a> {
    _held: MutexGuard<'a, ()>,
}

impl Store {
    /// Holds any other arrival, and any deletion, until it is dropped.
    pub(crate) fn alone(&self) -> Alone<'_> {
        Alone {
            _held: lock(&self.arriving),
        }
    }

    pub(crate) fn stage(&self) -> Res<Staged<'_>> {
        let folder = format!("{HALF}{}", uuid::Uuid::new_v4().simple());
        let path = self.folder().join(&folder);
        #[cfg(test)]
        super::moments::step().map_err(disk("the folder of the canvases"))?;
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
        let all = self.all_from(key)?.into_iter();
        let same = all.filter(|(_, came)| came.canvas == canvas);
        Ok(same.max_by_key(|(_, came)| came.nth))
    }

    /// Every canvas here that came from this key.
    pub(super) fn all_from(&self, key: &str) -> Res<Vec<(String, Came)>> {
        #[derive(Deserialize)]
        struct Only {
            came: Option<Came>,
        }
        let mut found = Vec::new();
        for id in self.ids()? {
            let Some(dir) = self.root.folder(&id) else {
                continue;
            };
            let read = dir.read(&rel(CANVAS), MAX_JSON)?;
            let came = read
                .and_then(|(bytes, _)| serde_json::from_slice::<Only>(&bytes).ok())
                .and_then(|only| only.came)
                .filter(|came| came.key == key);
            found.extend(came.map(|came| (id, came)));
        }
        Ok(found)
    }

    /// Whether something arrived for a canvas and isn't all in its place.
    pub(crate) fn is_arriving(&self, id: &str) -> bool {
        let folder = self.root.folder(id);
        folder.is_some_and(|dir| arriving(&dir).is_some())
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
    ///
    /// All of `staged` goes into the folder of this one in one step, and only
    /// then does any of it take its place: whatever stops this, whoever opens
    /// the canvas next goes on with it ([`Canvas::land`]).
    pub(crate) fn follow(&mut self, staged: &mut Staged) -> Res<Vec<u32>> {
        let theirs = &mut staged.canvas;
        let (Some(came), Some(was)) = (&theirs.file.came, &self.file.came) else {
            return Err(refuse(codes::PACKAGE, "this canvas came from nowhere"));
        };
        let mut news = theirs.round_numbers()?;
        news.retain(|n| was.rounds.get(n) != came.rounds.get(n));
        // What takes the most room changes nothing. Without the rest nobody
        // asks for them, and the next sweep takes them.
        self.bring_objects(theirs)?;
        theirs.changed(What::Canvas);
        theirs.save()?;
        Held::adopt(self.dir.root(), theirs.dir.root(), ARRIVING).map_err(disk(ARRIVING))?;
        staged.moved = true;
        match self.land()? {
            true => Ok(news),
            false => Err(refuse(
                codes::CHANGED,
                "somebody drew on this canvas in the moment the package arrived",
            )),
        }
    }

    /// Goes on with what arrived in the folder of this canvas and isn't all in
    /// its place: it was just moved there, or this worker was stopped, or the
    /// disk refused something. Whether it is in.
    ///
    /// It isn't when somebody drew here since. Then what they see is theirs,
    /// and the next package is told so.
    pub(super) fn land(&mut self) -> Res<bool> {
        let Some(dir) = arriving(&self.dir) else {
            return Ok(false);
        };
        // This file goes first when all of it is in.
        let file = dir.read(&rel(CANVAS), MAX_JSON)?;
        let file = file.and_then(|(bytes, _)| serde_json::from_slice(&bytes).ok());
        let mut is_in = false;
        if let Some(file) = file {
            let shelves = (self.facts, self.sizes);
            let staged = Canvas::new(self.id.clone(), dir.clone(), file, shelves, self.now);
            is_in = self.has(&staged);
            if !is_in && self.is_untouched(&staged)? {
                match self.take_places(&staged) {
                    Err(refusal) if refusal.code != codes::DISK => {
                        tracing::warn!(canvas = %self.id, "what arrived can't be taken in: {refusal}");
                        clear_away(&dir);
                        return Err(refusal);
                    }
                    done => done?,
                }
                is_in = true;
            }
        }
        clear_away(&dir);
        Ok(is_in)
    }

    /// Whether the package that made `staged` was the last one taken in here.
    fn has(&self, staged: &Canvas) -> bool {
        let last = |canvas: &Canvas| {
            let came = canvas.file.came.as_ref();
            came.map(|came| (came.nth, came.packages.last().cloned()))
        };
        last(self) == last(staged)
    }

    /// Whether every file is as this canvas or `staged` has it, and so nobody
    /// was here since the one began to become the other.
    fn is_untouched(&self, staged: &Canvas) -> Res<bool> {
        let (Some(was), Some(came)) = (&self.file.came, &staged.file.came) else {
            return Ok(false);
        };
        for n in self.round_numbers()? {
            let sha = self.round_sha(n)?;
            if ![was, came]
                .iter()
                .any(|one| one.rounds.get(&n) == Some(&sha))
            {
                return Ok(false);
            }
        }
        let agreed = objects::sha256(self.agreed()?.as_bytes());
        if ![&was.agreed, &came.agreed].contains(&&agreed) {
            return Ok(false);
        }
        let both = [&self.file, &staged.file];
        let boards = both.iter().flat_map(|file| &file.boards);
        let known: BTreeSet<&str> = boards
            .filter_map(|board| board.seen.as_ref())
            .chain(both.iter().flat_map(|file| file.files.values()))
            .map(|seen| seen.sha.as_str())
            .collect();
        let boards = self.dir.files("boards")?.into_iter();
        let boards = boards.filter(|(name, _)| is_board_name(name));
        let mut places: BTreeSet<String> =
            boards.map(|(name, _)| format!("boards/{name}")).collect();
        places.extend(both.iter().flat_map(|file| file.files.keys().cloned()));
        for place in places.iter().filter_map(|place| Rel::parse(place)) {
            let now = match self.dir.read(&place, MAX_FILE) {
                Err(refusal) if refusal.code == codes::TOO_BIG => return Ok(false),
                now => now?,
            };
            if now.is_some_and(|(bytes, _)| !known.contains(objects::sha256(&bytes).as_str())) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn bring_objects(&self, staged: &Canvas) -> Res<()> {
        for (sha, _) in objects::all(&staged.dir)? {
            if !objects::has(&self.dir, &sha)?
                && let Some(bytes) = objects::get(&staged.dir, &sha)?
            {
                objects::put(&self.dir, &bytes)?;
            }
        }
        Ok(())
    }

    /// Everything of `staged` takes its place, and `canvas.json` is the last
    /// one. Done again after it was stopped anywhere, it ends the same.
    fn take_places(&mut self, staged: &Canvas) -> Res<()> {
        let (Some(came), Some(was)) = (staged.file.came.clone(), self.file.came.clone()) else {
            return Ok(());
        };
        self.bring_objects(staged)?;
        let scene = Scene {
            boards: staged.file.boards.iter().map(Shown::from).collect(),
            sections: staged.file.sections.clone(),
        };
        self.put_on(&scene, &staged.files())?;
        let (before, now) = (self.agreed()?, staged.agreed()?);
        if before != now {
            self.agree(&before, &now)?;
        }
        let mut without = was.without_look.clone();
        for n in staged.round_numbers()? {
            if was.rounds.get(&n) == came.rounds.get(&n) {
                continue;
            }
            without.insert(n);
            let round = staged.read_round(n)?;
            self.dir.write(&rounds::place(n), &json(&round))?;
            // It may be open here since this canvas was.
            self.rounds.remove(&n);
            self.replies_went(&round.notes, round.created_at)?;
            self.file.last_round = self.file.last_round.max(n);
        }
        if self.file.title == was.title {
            self.file.title.clone_from(&came.title);
        }
        // Only here is it known what an earlier package had brought.
        self.file.came = Some(Came {
            without_look: self.without_look(without)?,
            ..was.then(came)
        });
        self.changed(What::Round);
        // Here the disk has to take all of it: what it refused is tried again.
        if self.disk_trouble.take().is_some() {
            return Err(refuse(codes::DISK, "what arrived isn't all in its place"));
        }
        self.save()
    }
}

/// What it leaves, the next one who opens the canvas clears away.
fn clear_away(arrived: &Dir) {
    let _ = arrived.remove(&rel(CANVAS));
    remove_all(arrived);
}

fn remove_all(dir: &Dir) {
    #[cfg(test)]
    if super::moments::step().is_err() {
        return;
    }
    let _ = std::fs::remove_dir_all(dir.root());
}
