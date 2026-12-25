//! One folder per canvas, readable by a person. Its files are the truth: each
//! time a canvas is opened, what is on disk is compared with what
//! `canvas.json` says of it.

pub mod agent;
pub(crate) mod arriving;
pub mod boards;
pub mod bring;
pub mod clock;
pub mod dir;
pub mod fonts;
pub mod keep;
pub mod layout;
pub mod library;
mod meanwhile;
#[cfg(test)]
mod meanwhile_tests;
pub mod model;
#[cfg(test)]
pub(crate) mod moments;
pub mod names;
pub mod notes;
pub mod objects;
pub mod once;
mod replies;
pub mod rounds;
pub mod saving;
pub mod sync;
pub(crate) mod taken;
#[cfg(test)]
pub(crate) mod testing;
pub mod watched;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{Res, bad, codes, disk, not_found, refuse};
use crate::page::{Facts, facts};
pub use clock::now;
use dir::Dir;
use model::{CanvasFile, Round, Scene};
use names::{Rel, is_slug, slug};

/// The largest file a canvas keeps: what the iii app shows of a picture.
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
/// `canvas.json` and a round. Far past what three hundred screens take.
pub(crate) const MAX_JSON: u64 = 16 * 1024 * 1024;
const CANVAS: &str = "canvas.json";
/// Pages whose words are kept in memory.
const MOST_FACTS: usize = 2_000;

/// Something that happened to a canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Changed {
        canvas_id: String,
        round: Option<u32>,
        what: What,
    },
    Notes {
        canvas_id: String,
        title: String,
        round: u32,
        count: usize,
    },
}

/// What changed in a canvas.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum What {
    /// It was made, renamed, tagged, put away or deleted.
    Canvas,
    /// A screen was drawn, changed or taken off.
    Boards,
    /// Places, sizes, sections, titles, or screens to come.
    Places,
    /// A round began or ended.
    Round,
    Notes,
    Agreed,
    /// Another conversation draws it.
    Agent,
    /// Pictures can be made since now, or an install of what makes them ended.
    Pictures,
}

type Hear = Box<dyn Fn(Event) + Send + Sync>;

/// Every canvas of this engine.
pub struct Store {
    root: Dir,
    locks: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    facts: FactsShelf,
    sizes: keep::Sizes,
    hear: Hear,
    open: Mutex<watched::Table>,
    /// Added to the clock, by tests that can't wait.
    ahead: AtomicI64,
    /// Canvases of other engines are taken in one at a time.
    arriving: Mutex<()>,
}

/// What pages say, by their sha256: reading one again costs more than keeping
/// this.
#[derive(Default)]
pub struct FactsShelf(Mutex<HashMap<String, Arc<Facts>>>);

impl FactsShelf {
    pub fn of(&self, sha: &str, html: impl FnOnce() -> Res<String>) -> Res<Arc<Facts>> {
        if let Some(found) = lock(&self.0).get(sha) {
            return Ok(found.clone());
        }
        let found = Arc::new(facts(&html()?)?);
        let mut shelf = lock(&self.0);
        if shelf.len() >= MOST_FACTS {
            shelf.clear();
        }
        shelf.insert(sha.to_string(), found.clone());
        Ok(found)
    }
}

/// A thread that failed while it held one of these left nothing half done:
/// what matters is on disk.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One canvas while it is open. What is changed in it is written once the work
/// on it ends.
pub struct Canvas<'a> {
    pub id: String,
    pub dir: Dir,
    pub file: CanvasFile,
    pub facts: &'a FactsShelf,
    sizes: &'a keep::Sizes,
    /// Milliseconds since 1970.
    pub now: i64,
    /// The conversation that works on it now, when it is known.
    hand: Option<String>,
    /// How the conversations around it are.
    heard: watched::Heard,
    rounds: BTreeMap<u32, Round>,
    changed_rounds: BTreeSet<u32>,
    changed: bool,
    events: Vec<Event>,
    /// Files were changed beside `canvas.json`.
    files_in: bool,
    /// What the disk refused, said to a person: what is looked at is how it
    /// was before, or what was asked is in and not all that goes with it.
    pub disk_trouble: Option<String>,
}

impl Store {
    pub fn new(root: PathBuf, hear: impl Fn(Event) + Send + Sync + 'static) -> Res<Self> {
        std::fs::create_dir_all(&root).map_err(disk("the folder of the canvases"))?;
        // The place itself may be behind a link: the person chose it.
        let root = root
            .canonicalize()
            .map_err(disk("the folder of the canvases"))?;
        let root = Dir::new(root);
        root.sweep_folders()?;
        Ok(Self {
            root,
            locks: Mutex::default(),
            facts: FactsShelf::default(),
            sizes: keep::Sizes::default(),
            hear: Box::new(hear),
            open: Mutex::default(),
            ahead: AtomicI64::new(0),
            arriving: Mutex::default(),
        })
    }

    pub fn now(&self) -> i64 {
        now() + self.ahead.load(Ordering::Relaxed)
    }

    /// Moves the clock.
    pub fn pass(&self, milliseconds: i64) {
        self.ahead.fetch_add(milliseconds, Ordering::Relaxed);
    }

    /// Where they all are.
    pub fn folder(&self) -> &std::path::Path {
        self.root.root()
    }

    pub fn folder_of(&self, id: &str) -> PathBuf {
        self.root.root().join(id)
    }

    fn tell(&self, events: Vec<Event>) {
        let mut told: Vec<Event> = Vec::new();
        for event in events {
            if !told.contains(&event) {
                told.push(event.clone());
                (self.hear)(event);
            }
        }
    }

    fn gate(&self, id: &str) -> Res<Arc<Mutex<()>>> {
        if !is_slug(id) || self.root.folder(id).is_none() {
            return Err(no_canvas(id));
        }
        Ok(lock(&self.locks).entry(id.to_string()).or_default().clone())
    }

    fn open(&self, id: &str) -> Res<Canvas<'_>> {
        let dir = self.root.folder(id).ok_or_else(|| no_canvas(id))?;
        let (bytes, _) = dir
            .read(&rel(CANVAS), MAX_JSON)?
            .ok_or_else(|| no_canvas(id))?;
        let file: CanvasFile = serde_json::from_slice(&bytes).map_err(|error| {
            refuse(
                codes::BROKEN,
                format!(
                    "{id}/{CANVAS} can't be read, and nothing was written over it: {error}. Correct it in {}",
                    self.folder().display()
                ),
            )
        })?;
        let mut canvas = Canvas::new(
            id.to_string(),
            dir,
            file,
            (&self.facts, &self.sizes),
            self.now(),
        );
        canvas.find_replies()?;
        canvas.find_rounds()?;
        Ok(canvas)
    }

    /// An id nobody has, that reads like the title.
    fn free_id(&self, title: &str) -> String {
        loop {
            let end = uuid::Uuid::new_v4().simple().to_string();
            let id = format!("{}-{}", slug(title, "canvas", 48), &end[..4]);
            if self.root.folder(&id).is_none() {
                return id;
            }
        }
    }

    /// Starts a canvas, with what `work` puts in it.
    pub fn create<T>(
        &self,
        title: &str,
        work: impl FnOnce(&mut Canvas) -> Res<T>,
    ) -> Res<(String, T)> {
        let title = title_from(title)?;
        let id = self.free_id(&title);
        let now = self.now();
        let file = CanvasFile {
            title,
            created_at: now,
            updated_at: now,
            replied: Some(BTreeMap::new()),
            ..CanvasFile::default()
        };
        let dir = Dir::new(self.root.root().join(&id));
        let mut canvas = Canvas::new(id.clone(), dir, file, (&self.facts, &self.sizes), now);
        canvas.changed(What::Canvas);
        // Nothing is on disk while it can still be refused.
        let value = work(&mut canvas)?;
        let made = std::fs::create_dir(canvas.dir.root()).map_err(disk(&id));
        if let Err(refusal) = made.and_then(|()| canvas.save()) {
            let _ = self.root.remove_folder(&id);
            return Err(canvas.unkept(refusal));
        }
        self.leave(&canvas);
        let events = canvas.events;
        self.tell(events);
        Ok((id, value))
    }

    /// For good, with every version of it.
    pub fn delete(&self, id: &str) -> Res<CanvasFile> {
        let file = {
            // What arrives for it is in before, or finds nothing.
            let alone = self.alone();
            let gate = self.gate(id)?;
            let _alone = lock(&gate);
            // One that can't be read can be deleted.
            let file = self.open(id).map(|canvas| canvas.file).unwrap_or_default();
            // It was when it arrived, unless something went wrong right then.
            if let Some(Err(refusal)) = file.came.as_ref().map(|came| self.remember(&alone, came)) {
                tracing::warn!(canvas = %id, "the package it came in may be taken in again: {refusal}");
            }
            self.root.remove_folder(id)?;
            lock(&self.locks).remove(id);
            self.forget(id);
            file
        };
        self.tell(vec![Event::Changed {
            canvas_id: id.to_string(),
            round: None,
            what: What::Canvas,
        }]);
        Ok(file)
    }

    /// The folders that hold a canvas, by name.
    fn ids(&self) -> Res<Vec<String>> {
        let folders = self.root.folders("")?;
        Ok(folders
            .into_iter()
            .filter(|id| is_slug(id))
            .filter(|id| {
                let folder = self.root.folder(id);
                folder.is_some_and(|dir| matches!(dir.stat(&rel(CANVAS)), Ok(Some(_))))
            })
            .collect())
    }
}

fn no_canvas(id: &str) -> crate::error::Refusal {
    let id: String = id.chars().take(80).collect();
    not_found(format!(
        "there is no canvas {id:?}. canvas::list has them all"
    ))
}

/// A place the worker itself names.
pub(crate) fn rel(path: &str) -> Rel {
    Rel::parse(path).expect("the worker's own names are plain")
}

/// One line of words somebody wrote, up to `max` letters.
pub fn line(words: &str, max: usize, what: &str) -> Res<String> {
    let words = words
        .split_whitespace()
        .map(|word| word.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    if words.chars().count() > max {
        return Err(refuse(
            codes::TOO_BIG,
            format!("{what} has more than {max} letters"),
        ));
    }
    Ok(words)
}

pub(crate) fn title_from(title: &str) -> Res<String> {
    let title = line(title, 120, "the title")?;
    if title.is_empty() {
        return Err(bad("a canvas needs a title"));
    }
    Ok(title)
}

impl<'a> Canvas<'a> {
    fn new(
        id: String,
        dir: Dir,
        file: CanvasFile,
        (facts, sizes): (&'a FactsShelf, &'a keep::Sizes),
        now: i64,
    ) -> Self {
        Self {
            id,
            dir,
            file,
            facts,
            sizes,
            now,
            hand: None,
            heard: watched::Heard::default(),
            rounds: BTreeMap::new(),
            changed_rounds: BTreeSet::new(),
            changed: false,
            events: Vec::new(),
            files_in: false,
            disk_trouble: None,
        }
    }

    /// Where a file of it is on this machine.
    pub fn path(&self, place: &Rel) -> PathBuf {
        self.dir.root().join(place.as_str())
    }

    pub fn scene(&self) -> Scene {
        Scene::from(&self.file)
    }

    /// Says that something changed: it is written, and told once it is.
    pub fn changed(&mut self, what: What) {
        self.changed = true;
        self.file.updated_at = self.now;
        let round = self.drawing().map(|round| round.n);
        self.events.push(Event::Changed {
            canvas_id: self.id.clone(),
            round,
            what,
        });
    }

    /// Something to write that nobody needs to hear of.
    fn touched(&mut self) {
        self.changed = true;
    }

    /// `agreed.md`: what the person and the agents settled.
    pub fn agreed(&self) -> Res<String> {
        let found = self.dir.read(&rel("agreed.md"), MAX_AGREED * 4)?;
        Ok(found.map_or_else(String::new, |(bytes, _)| {
            String::from_utf8_lossy(&bytes).into_owned()
        }))
    }

    /// `was` is what `text` was made of.
    pub fn agree(&mut self, was: &str, text: &str) -> Res<()> {
        if text.len() as u64 > MAX_AGREED {
            return Err(refuse(
                codes::TOO_BIG,
                format!("what was agreed is over {MAX_AGREED} bytes"),
            ));
        }
        self.room()?;
        let place = rel("agreed.md");
        let seen = objects::sha256(was.as_bytes());
        let (theirs, ours) = match text.trim_end() {
            "" => (self.dir.take(&place, Some(&seen))?, String::new()),
            text => {
                let text = format!("{text}\n");
                let half = self.dir.half(&place, text.as_bytes())?;
                (half.over(Some(&seen))?, objects::sha256(text.as_bytes()))
            }
        };
        // Letters nobody can read were read as something else.
        if let Some(theirs) = theirs.filter(|now| String::from_utf8_lossy(&now.bytes) != was) {
            self.give_back(theirs, &ours)?;
            return Err(refuse(
                codes::CHANGED,
                "somebody saved agreed.md right now, and nothing was written: read it again, then change it",
            ));
        }
        self.files_are_in();
        self.changed(What::Agreed);
        Ok(())
    }
}

/// Of `agreed.md`: an agent reads all of it each time.
pub(crate) const MAX_AGREED: u64 = 20_000;

pub(crate) fn json<T: Serialize>(value: &T) -> Vec<u8> {
    let mut text = serde_json::to_vec_pretty(value).expect("a canvas is plain JSON");
    text.push(b'\n');
    text
}
