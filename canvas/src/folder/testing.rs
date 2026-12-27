//! A canvas on a disk of its own, for the tests.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::boards::{Draw, Outline};
use super::model::{Board, Change, Round};
use super::{Canvas, Event, Store};
use crate::error::Res;

pub struct Box_ {
    pub store: Arc<Store>,
    pub id: String,
    pub heard: Arc<Mutex<Vec<Event>>>,
    folder: tempfile::TempDir,
}

pub fn outline(id: &str) -> Outline {
    Outline {
        id: id.into(),
        ..Outline::default()
    }
}

impl Canvas<'_> {
    pub fn place_at(&mut self, id: &str, x: i32, y: i32) -> Res<()> {
        let at = (Some(x), Some(y));
        self.place(vec![Outline { at, ..outline(id) }], false)
    }

    pub fn resize(&mut self, id: &str, w: i32, h: i32) -> Res<()> {
        let size = (Some(w), Some(h));
        self.place(
            vec![Outline {
                size,
                ..outline(id)
            }],
            false,
        )
    }
}

/// One canvas, with nothing in it.
pub fn canvas() -> Box_ {
    let folder = tempfile::tempdir().unwrap();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let hear = heard.clone();
    let store = Store::new(folder.path().join("canvas"), move |event| {
        hear.lock().unwrap().push(event);
    });
    let store = Arc::new(store.unwrap());
    let (id, ()) = store.create("Checkout in one page", |_| Ok(())).unwrap();
    std::fs::create_dir_all(store.folder_of(&id).join("boards")).unwrap();
    Box_ {
        store,
        id,
        heard,
        folder,
    }
}

impl Box_ {
    pub fn path(&self, rel: &str) -> PathBuf {
        self.store.folder_of(&self.id).join(rel)
    }

    /// As an agent does with its own tools.
    pub fn file(&self, rel: &str, bytes: impl AsRef<[u8]>) {
        let path = self.path(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    pub fn with<T>(&self, work: impl FnOnce(&mut Canvas) -> Res<T>) -> Res<T> {
        self.store.with(&self.id, work)
    }

    pub fn boards(&self) -> Vec<Board> {
        self.with(|canvas| Ok(canvas.file.boards.clone())).unwrap()
    }

    pub fn board(&self, id: &str) -> Board {
        let boards = self.boards();
        boards.into_iter().find(|board| board.id == id).unwrap()
    }

    pub fn draw(&self, id: &str, page: &str) -> Board {
        let draw = Draw {
            id: id.into(),
            bytes: page.into(),
            ..Draw::default()
        };
        self.with(|canvas| canvas.draw(draw)).unwrap()
    }

    pub fn round(&self, n: u32) -> Round {
        self.with(|canvas| canvas.round(n).cloned()).unwrap()
    }

    /// Ends the round, whatever it left.
    pub fn finish(&self) -> Vec<Change> {
        self.with(|canvas| canvas.close_round(None))
            .unwrap()
            .changed
    }

    /// The same disk, opened by another process.
    pub fn again(self) -> Self {
        let store = Store::new(self.folder.path().join("canvas"), |_| {});
        let store = Arc::new(store.unwrap());
        Self { store, ..self }
    }

    pub fn heard(&self) -> Vec<Event> {
        std::mem::take(&mut self.heard.lock().unwrap())
    }
}
