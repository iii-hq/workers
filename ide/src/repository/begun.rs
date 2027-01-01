//! The folder of a new repository until it is done: what is noted of it, its
//! README, and what is taken away again when the call breaks off.

use std::fs;
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::create::CreateResponse;
use super::note;
use super::place::Made;
use super::restart::REMEMBERED_MS;
use crate::fs::error::FsError;
use crate::worktree::list::gone;

pub const README: &str = "README.md";
/// So long a call waits for another one with its key: longer than one usually takes.
const WAIT: Duration = Duration::from_secs(90);

/// A caller's key. While somebody has it, no other call goes on with it, and
/// no other worker either.
pub struct Key {
    dir: PathBuf,
    id: String,
    _held: fs::File,
}

/// What a call with a key leaves for the next one with the same.
#[derive(Deserialize, Serialize)]
pub struct Note {
    pub name: String,
    pub made: Made,
    /// `None` until it is done.
    #[serde(default)]
    pub answer: Option<CreateResponse>,
}

impl Key {
    /// `own` is this worker's data folder.
    pub async fn take(own: &Path, key: &str) -> Result<Self, FsError> {
        let dir = own.join("created");
        // A key is any text, and no name for a file.
        let id = format!("{:x}", Sha256::digest(key.as_bytes()));
        let began = Instant::now();
        loop {
            let busy = match note::lock(&dir, &id) {
                Ok(held) => {
                    return Ok(Self {
                        dir,
                        id,
                        _held: held,
                    });
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => began.elapsed() < WAIT,
                Err(e) => return Err(unsaved(e)),
            };
            if !busy {
                let message = "another call with this key is still at work: ask again later";
                return Err(FsError::new("S216", message));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn file(&self) -> PathBuf {
        note::note_of(&self.dir, &self.id)
    }

    /// `None` when nothing was noted yet. What is there and cannot be read is
    /// no "nothing": the repository of this key can be made already.
    pub fn note(&self) -> Result<Option<Note>, FsError> {
        let file = self.file();
        let read = match fs::read(&file) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            read => read,
        };
        let note = read.and_then(|text| note::parsed(&text));
        note.map(Some).map_err(|e| {
            let file = file.display();
            let message = format!(
                "a repository was begun with this key, but the note of it cannot be read ({e}). \
                 Look whether the repository is there; without {file} the key makes a new one."
            );
            FsError::new("S216", message)
        })
    }

    /// The lock's file stays: another call can be waiting for it.
    fn forget(&self) {
        let _ = fs::remove_file(self.file());
    }

    /// Forgets the keys that were used last longer ago than a clone is
    /// remembered.
    fn forget_old(&self) {
        let remembered = Duration::from_millis(REMEMBERED_MS);
        let long_ago = |file: &Path| match file.metadata().and_then(|meta| meta.modified()) {
            Ok(at) => at.elapsed().is_ok_and(|age| age > remembered),
            Err(e) => e.kind() == ErrorKind::NotFound,
        };
        for lock in self.dir.read_dir().into_iter().flatten().flatten() {
            let lock = lock.path();
            let Some(id) = lock.file_stem().and_then(|id| id.to_str()) else {
                continue;
            };
            let is_lock = lock.extension().is_some_and(|end| end == "lock");
            // A key without a note is old by its lock alone.
            if is_lock
                && long_ago(&lock)
                && long_ago(&note::note_of(&self.dir, id))
                && let Ok(_held) = note::lock(&self.dir, id)
            {
                // What stays is tried again another time.
                let _ = note::forget(&self.dir, id);
            }
        }
    }
}

fn unsaved(e: io::Error) -> FsError {
    FsError::new(
        "S216",
        format!("the new repository could not be noted: {e}"),
    )
}

/// The folder of a repository that is not done yet.
pub struct New<'a> {
    pub name: &'a str,
    pub made: Made,
    pub key: Option<&'a Key>,
    /// This call made it, so it goes with it when the call breaks off.
    pub goes: bool,
}

impl New<'_> {
    /// Before anything is in it.
    pub fn save(&self) -> Result<(), FsError> {
        self.write(None).map_err(unsaved)
    }

    fn write(&self, answer: Option<CreateResponse>) -> io::Result<()> {
        let Some(key) = self.key else {
            return Ok(());
        };
        let note = Note {
            name: self.name.into(),
            made: self.made.clone(),
            answer,
        };
        note::write(&key.file(), &note)
    }

    pub fn done(mut self, answer: CreateResponse) -> CreateResponse {
        self.goes = false;
        if let Err(error) = self.write(Some(answer.clone())) {
            // The same key finds the folder again, and what is in it.
            tracing::warn!(%error, "a new repository could not be noted as done");
        }
        if let Some(key) = self.key {
            key.forget_old();
        }
        answer
    }

    /// `why` it did not work, and whether the folder is still there.
    pub fn broke_off(mut self, mut why: FsError) -> FsError {
        if let Err(stays) = self.undo() {
            let place = self.made.place.display();
            let message = why.message.trim_end_matches('.');
            why.message = format!("{message}. The folder {place} stays: {stays}.");
        }
        if let Some(key) = self.key {
            key.forget();
        }
        why
    }

    fn undo(&mut self) -> io::Result<()> {
        self.goes = false;
        let place = &self.made.place;
        if gone(place) {
            return Ok(());
        }
        let readme = readme(self.name);
        if !only_ours(&self.made, &readme) {
            return Err(io::Error::other("something else is in it by now"));
        }
        if !is_unused(&place.join(".git")) {
            return Err(io::Error::other("somebody may have worked in it by now"));
        }
        take_away(place, &readme)
    }
}

impl Drop for New<'_> {
    /// Nobody waits any more, as when the worker ends.
    fn drop(&mut self) {
        if !self.goes {
            return;
        }
        match self.undo() {
            Ok(()) => {
                if let Some(key) = self.key {
                    key.forget();
                }
            }
            // With its note: the same key can go on in it.
            Err(error) => tracing::warn!(%error, "the folder of a new repository stays"),
        }
    }
}

pub fn readme(name: &str) -> String {
    format!("# {name}\n")
}

/// Nothing that is there already is written over: only the rest of a README
/// that a call with the same key began.
pub fn write_readme(place: &Path, name: &str) -> Result<(), FsError> {
    let (file, text) = (place.join(README), readme(name));
    let failed = |e: io::Error| FsError::from_io(&file.to_string_lossy(), e);
    let new = fs::File::options().write(true).create_new(true).open(&file);
    let (mut open, there) = match new {
        Ok(new) => (new, 0),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            started(&file, &text).ok_or_else(|| {
                let message = format!("{} is somebody else's.", file.display());
                FsError::new("S213", message)
            })?
        }
        Err(e) => return Err(failed(e)),
    };
    open.write_all(&text.as_bytes()[there..]).map_err(failed)
}

/// `file` when it holds a start of `text` and is no link, open to go on at its
/// end, and how much of it is there.
fn started(file: &Path, text: &str) -> Option<(fs::File, usize)> {
    let meta = file.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > text.len() as u64 {
        return None;
    }
    let mut how = fs::File::options();
    how.read(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        how.custom_flags(libc::O_NOFOLLOW);
    }
    let mut open = how.open(file).ok()?;
    let mut there = Vec::new();
    open.read_to_end(&mut there).ok()?;
    let is_start = text.as_bytes().starts_with(&there);
    is_start.then_some((open, there.len()))
}

/// It is that very folder, with nothing but a `.git` and our README in it.
pub fn only_ours(made: &Made, readme: &str) -> bool {
    let Ok(mut entries) = made.place.read_dir() else {
        return false;
    };
    let ours = |entry: fs::DirEntry| match entry.file_name().to_str() {
        // Of a link itself, not of what it points to.
        Some(".git") => entry.file_type().is_ok_and(|kind| kind.is_dir()),
        Some(README) => started(&entry.path(), readme).is_some(),
        _ => false,
    };
    made.is_at(&made.place) && entries.all(|entry| entry.is_ok_and(ours))
}

/// Whether `git`, a `.git` folder, has no commit, no stash and no remote. One
/// that cannot be read, or keeps its refs in another way, counts as used.
fn is_unused(git: &Path) -> bool {
    let text = |name: &str| match fs::read_to_string(git.join(name)) {
        Err(e) if e.kind() == ErrorKind::NotFound => Some(String::new()),
        text => text.ok(),
    };
    let is_remote = |line: &str| {
        line.trim_start()
            .to_ascii_lowercase()
            .starts_with("[remote")
    };
    let on_a_branch = text("HEAD").is_some_and(|head| head.is_empty() || head.starts_with("ref: "));
    // A commit can be left that no branch has any more.
    let no_log = text("logs/HEAD").is_some_and(|log| log.is_empty());
    let no_remote = text("config").is_some_and(|config| !config.lines().any(is_remote));
    let mut refs = walkdir::WalkDir::new(git.join("refs")).into_iter();
    let no_ref = refs.all(|entry| match entry {
        Ok(entry) => entry.file_type().is_dir(),
        Err(e) => e
            .io_error()
            .is_some_and(|e| e.kind() == ErrorKind::NotFound),
    });
    on_a_branch && no_log && no_remote && no_ref && gone(&git.join("packed-refs"))
}

/// Whether a killed git left a lock that the next commit would stop at.
pub fn has_a_left_lock(git: &Path) -> bool {
    let is_lock = |path: &Path| path.extension().is_some_and(|end| end == "lock");
    let refs = walkdir::WalkDir::new(git.join("refs"));
    let mut refs = refs.into_iter().flatten();
    git.join("HEAD.lock").exists() || refs.any(|entry| is_lock(entry.path()))
}

/// Each thing by its name, so that what somebody adds meanwhile stays, and the
/// folder with it.
fn take_away(place: &Path, readme: &str) -> io::Result<()> {
    match fs::remove_dir_all(place.join(".git")) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let file = place.join(README);
    if started(&file, readme).is_some() {
        fs::remove_file(file)?;
    }
    fs::remove_dir(place)
}

#[cfg(test)]
#[path = "begun_tests.rs"]
mod tests;
