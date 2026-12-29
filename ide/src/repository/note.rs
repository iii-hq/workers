//! What is on the disk about each clone, so that a restart knows it: one file
//! each, in this worker's data folder.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::follow::interrupted;
use super::place::Made;
use super::status::{CloneStatus, State};
use crate::jobs::now_ms;

/// What is on the disk about a clone, so that a restart knows it.
#[derive(Clone, Deserialize, Serialize)]
pub struct Record {
    pub status: CloneStatus,
    #[serde(default)]
    pub key: Option<String>,
    /// The folder git fills, while there is one.
    #[serde(default)]
    pub made: Option<Made>,
}

fn notes(dir: &Path) -> impl Iterator<Item = PathBuf> {
    let notes = fs::read_dir(dir).into_iter().flatten().flatten();
    let notes = notes.map(|entry| entry.path());
    notes.filter(|path| path.extension().is_some_and(|end| end == "json"))
}

/// What a note says. An error only names the place: the parser's own words can
/// quote what is there, such as an address.
pub fn parsed<T: DeserializeOwned>(note: &[u8]) -> io::Result<T> {
    serde_json::from_slice(note).map_err(|e| {
        let place = format!("line {}, column {}", e.line(), e.column());
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("not readable at {place}"),
        )
    })
}

fn read(note: &Path) -> io::Result<Record> {
    parsed(&fs::read(note)?)
}

/// Every record in `dir` that can be read.
pub fn all(dir: &Path) -> Vec<Record> {
    notes(dir).filter_map(|note| read(&note).ok()).collect()
}

/// The one record, as it is by now.
pub fn one(dir: &Path, id: &str) -> io::Result<Record> {
    read(&note_of(dir, id))
}

/// The records in `dir` that cannot be read, and why.
pub fn unreadable(dir: &Path) -> Vec<(PathBuf, io::Error)> {
    let failed = notes(dir).filter_map(|note| {
        let error = read(&note).err()?;
        Some((note, error))
    });
    // One can go in this very moment.
    failed
        .filter(|(_, error)| error.kind() != io::ErrorKind::NotFound)
        .collect()
}

/// How it ended when the worker that ran it died: done, when only the last
/// note was missing.
pub fn ended_without_us(record: &mut Record) {
    let status = &mut record.status;
    let target = PathBuf::from(&status.path);
    status.revision += 1;
    status.ended_at = Some(now_ms());
    status.now_at(None);
    if record.made.as_ref().is_some_and(|made| made.is_at(&target)) {
        status.state = State::Done;
        record.made = None;
        return;
    }
    status.state = State::Interrupted;
    status.found = None;
    status.failure = Some(interrupted());
}

pub fn note_of(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.json"))
}

fn lock_of(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.lock"))
}

pub fn save(dir: &Path, record: &Record) -> io::Result<()> {
    write(&note_of(dir, &record.status.id), record)
}

/// In one step: a crash leaves the note from before.
pub fn write(note: &Path, what: &impl Serialize) -> io::Result<()> {
    let new = note.with_extension("new");
    fs::write(&new, serde_json::to_vec(what)?)?;
    fs::rename(new, note)
}

/// The system's lock, for as long as the file is held. `WouldBlock` when
/// another worker has it.
pub fn lock(dir: &Path, id: &str) -> io::Result<fs::File> {
    fs::create_dir_all(dir)?;
    let mut how = fs::File::options();
    let file = how.write(true).create(true).truncate(false);
    let file = file.open(lock_of(dir, id))?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

pub fn unlock(dir: &Path, id: &str) {
    let _ = fs::remove_file(lock_of(dir, id));
}

pub fn forget(dir: &Path, id: &str) -> io::Result<()> {
    match fs::remove_file(note_of(dir, id)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => unlock(dir, id),
    }
    Ok(())
}
