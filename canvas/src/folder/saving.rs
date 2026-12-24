//! What the disk has to take, and what is said when it doesn't. A disk with no
//! room holds nobody from looking, and what it refused is never said to be
//! there, nor what is there to be lost.

use super::{CANVAS, Canvas, Event, Store, json, lock, rel, rounds};
use crate::error::{Refusal, Res, codes};

impl Store {
    /// Runs `work` on a canvas, alone, and writes what it changed. What
    /// happened is told once it is on disk, and nothing is when it fails.
    pub fn with<T>(&self, id: &str, work: impl FnOnce(&mut Canvas) -> Res<T>) -> Res<T> {
        let (value, events) = {
            let gate = self.gate(id)?;
            let _alone = lock(&gate);
            let mut canvas = self.open(id)?;
            // What was found on disk stays true if `work` is refused.
            let found = match self.catch_up(&mut canvas) {
                Ok(found) => found,
                Err(refusal) => return Err(canvas.unkept(refusal)),
            };
            let done = work(&mut canvas).and_then(|value| canvas.save_rest().map(|()| value));
            match done {
                Ok(value) => {
                    self.leave(&canvas);
                    (Ok(value), [found, canvas.events].concat())
                }
                Err(refusal) => (Err(canvas.unkept(refusal)), found),
            }
        };
        self.tell(events);
        value
    }

    /// Runs `work`, which only looks. When nothing can be written it sees the
    /// canvas as it was the last time something could, and
    /// [`Canvas::disk_trouble`] says so.
    pub fn look<T>(&self, id: &str, work: impl FnOnce(&mut Canvas) -> Res<T>) -> Res<T> {
        let (value, events) = {
            let gate = self.gate(id)?;
            let _alone = lock(&gate);
            let mut canvas = self.open(id)?;
            let found = match self.catch_up(&mut canvas) {
                Ok(found) => found,
                Err(refusal) if refusal.code == codes::DISK => {
                    canvas = self.open(id)?;
                    canvas.heard = self.heard_of(id);
                    canvas.no_future();
                    canvas.disk_trouble = Some(format!(
                        "The engine's machine can't write to its disk ({}). This is how the canvas was the last time it \
                         could.",
                        refusal.message
                    ));
                    Vec::new()
                }
                Err(refusal) => return Err(refusal),
            };
            (work(&mut canvas), found)
        };
        self.tell(events);
        value
    }

    /// Takes in what happened since the canvas was last open, and writes it.
    fn catch_up(&self, canvas: &mut Canvas) -> Res<Vec<Event>> {
        canvas.heard = self.heard_of(&canvas.id);
        canvas.no_future();
        canvas.land()?;
        canvas.settle()?;
        canvas.sync()?;
        canvas.save()?;
        self.leave(canvas);
        Ok(std::mem::take(&mut canvas.events))
    }
}

impl Canvas<'_> {
    /// The rounds first: a crash between the two leaves a round that the next
    /// one who opens the canvas finds by its name. All of it is on the disk
    /// before any of it takes its place: with no room, nothing changes.
    pub(super) fn save(&mut self) -> Res<()> {
        let mut halves = self.half_rounds()?;
        if self.changed {
            halves.push(self.dir.half(&rel(CANVAS), &json(&self.file))?);
        }
        for half in halves {
            half.land()?;
        }
        self.changed_rounds.clear();
        self.changed = false;
        Ok(())
    }

    pub(super) fn save_rounds(&mut self) -> Res<()> {
        for half in self.half_rounds()? {
            half.land()?;
        }
        self.changed_rounds.clear();
        Ok(())
    }

    fn half_rounds(&self) -> Res<Vec<super::dir::Half>> {
        let rounds = self.changed_rounds.iter();
        let rounds = rounds.filter_map(|n| Some((*n, self.rounds.get(n)?)));
        rounds
            .map(|(n, round)| self.dir.half(&rounds::place(n), &json(round)))
            .collect()
    }

    /// Refused when `canvas.json` couldn't be written now: asked before files
    /// are changed, which that one then has to speak of.
    pub(super) fn room(&self) -> Res<()> {
        self.dir.half(&rel(CANVAS), &json(&self.file)).map(drop)
    }

    /// Files are in their places from here on: what the disk refuses after
    /// that is told, and is no error.
    pub(super) fn files_are_in(&mut self) {
        self.files_in = true;
    }

    /// Goes on after what the disk refused, once files are in their places.
    pub(super) fn go_on(&mut self, done: Res<()>) -> Res<()> {
        match done {
            Err(refusal) if refusal.code == codes::DISK && self.files_in => {
                self.disk_trouble.get_or_insert_with(|| {
                    format!(
                        "The files are in their places, and the engine's machine can't write the rest to its disk: what \
                         round they are of, and where each screen stands ({}). The next call that can write takes them in.",
                        refusal.message
                    )
                });
                Ok(())
            }
            done => done,
        }
    }

    /// Writes what is left to write, as [`Store::with`] does at the end.
    /// Asked for sooner by whoever has to tell how it went.
    pub fn save_rest(&mut self) -> Res<()> {
        if self.disk_trouble.is_some() {
            return Ok(());
        }
        let saved = self.save();
        self.go_on(saved)
    }

    /// A refusal of the disk says what became of the request.
    pub(super) fn unkept(&self, refusal: Refusal) -> Refusal {
        if refusal.code != codes::DISK {
            return refusal;
        }
        let kept = match self.files_in {
            true => "The files were changed, and the rest wasn't kept",
            false => "Nothing was kept",
        };
        Refusal {
            message: format!(
                "the engine's machine can't write to its disk ({}). {kept}: make room there, and try again",
                refusal.message
            ),
            ..refusal
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::super::boards::Draw;
    use super::super::testing::*;
    use super::*;

    impl Box_ {
        /// Nothing can be made in this folder of the canvas any more, or it
        /// can again: as a disk with no room, for what is written there.
        fn full(&self, folder: &str, full: bool) {
            let mode = std::fs::Permissions::from_mode(if full { 0o555 } else { 0o755 });
            std::fs::set_permissions(self.path(folder), mode).unwrap();
        }
    }

    fn page(id: &str, page: &str) -> Draw {
        Draw {
            id: id.into(),
            bytes: page.into(),
            ..Draw::default()
        }
    }

    #[test]
    fn a_full_disk_holds_nobody_from_looking() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        box_.full("", true);
        // An agent's own editor writes where there is still room.
        std::fs::write(box_.path("boards/cart.html"), "<p>2").unwrap();
        let look = || {
            let look = |canvas: &mut Canvas| {
                Ok((
                    canvas.page("cart")?,
                    canvas.round(1)?.n,
                    canvas.disk_trouble.clone(),
                ))
            };
            box_.store.look(&box_.id, look).unwrap()
        };
        let (shown, _, trouble) = look();
        assert_eq!(shown, "<p>1", "as it was when it last could be written");
        assert!(trouble.unwrap().contains("can't write to its disk"));
        let (all, unreadable) = box_
            .store
            .each(|canvas| Ok(canvas.disk_trouble.is_some()))
            .unwrap();
        assert_eq!((all, unreadable), (vec![true], vec![]));
        box_.full("", false);
        let (shown, _, trouble) = look();
        assert_eq!((shown.as_str(), trouble), ("<p>2", None));
    }

    #[test]
    fn what_isnt_kept_says_so_and_leaves_what_was() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let before = std::fs::read(box_.path("canvas.json")).unwrap();
        let halves = |folder: &str| {
            let names = std::fs::read_dir(box_.path(folder)).unwrap();
            let names = names.map(|name| name.unwrap().file_name().into_string().unwrap());
            names.filter(|name| name.starts_with('.')).count()
        };
        for full in ["", "rounds", "boards", "objects"] {
            box_.full(full, true);
            // A page nobody ever saw: its bytes need a folder of their own.
            let new = format!("<p>new, with {full:?} full");
            let refused = box_
                .with(|canvas| canvas.draw(page("cart", &new)))
                .unwrap_err();
            box_.full(full, false);
            assert_eq!(refused.code, codes::DISK, "{full}");
            assert!(refused.message.contains("Nothing was kept"), "{refused}");
            assert_eq!(
                std::fs::read(box_.path("boards/cart.html")).unwrap(),
                b"<p>1",
                "{full}"
            );
            assert_eq!(std::fs::read(box_.path("canvas.json")).unwrap(), before);
            assert_eq!(halves("") + halves("boards") + halves("rounds"), 0);
        }
        // Nor half of a change that is in two files.
        box_.finish();
        box_.with(|canvas| {
            canvas.add_note(super::super::model::Note {
                words: "Larger".into(),
                ..Default::default()
            })
        })
        .unwrap();
        for full in ["", "rounds"] {
            box_.full(full, true);
            let refused = box_
                .with(|canvas| canvas.send_notes(None, None))
                .unwrap_err();
            box_.full(full, false);
            assert!(refused.message.contains("Nothing was kept"), "{refused}");
            assert!(!box_.path("rounds/002.json").exists(), "{full}");
        }
        let (n, count) = box_.with(|canvas| canvas.send_notes(None, None)).unwrap();
        assert_eq!((n, count), (2, 1));
    }

    #[test]
    fn what_went_in_is_no_error() {
        let box_ = canvas();
        box_.draw("cart", "<p>1");
        let trouble = box_.with(|canvas| {
            // The disk fills between the page and what is said of it.
            canvas.files_are_in();
            let full = || Err(crate::error::refuse(codes::DISK, "canvas.json: no space"));
            canvas.go_on(full())?;
            canvas.changed(super::super::What::Boards);
            canvas.save_rest()?;
            Ok(canvas.disk_trouble.clone())
        });
        assert!(trouble.unwrap().unwrap().contains("in their places"));
    }
}
