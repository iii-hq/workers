//! What a restart of this worker does to the commands of a chat.
//!
//! Jobs are only in memory ([`crate::jobs`]). So that none vanishes without a word,
//! each host job that a chat owns has a small file while it runs. A file that is left
//! when the worker starts belongs to a job the restart ended or lost:
//!
//! - It comes back as an ended job ([`restore`]). `shell::status` has an answer, and an
//!   observer of the job is notified by the replay it gets for any job that ended before it
//!   was added ([`crate::job_events`]).
//! - Its chat gets one line that says so ([`tell`]). No turn starts from it.
//!
//! A file holds the program's name, never its arguments: they can hold a password.

use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::calls::CallFwd;
use crate::jobs::{self, JobHandle, JobRecord, JobStatus, Origin, StoppedBy};

/// A worker that is just ending still has the folder for a moment.
const LOCK_WITHIN: Duration = Duration::from_secs(5);
/// The session worker can start after this one.
const TELL_AGAIN: Duration = Duration::from_secs(if cfg!(test) { 0 } else { 5 });
const TELL_TRIES: usize = 60;
/// The extension of a file that is still being written.
const HALF: &str = "tmp";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Entry {
    job_id: String,
    session_id: String,
    program: String,
    started_at_ms: u64,
    /// The process group it leads.
    group: Option<u32>,
    /// [`crate::job_guard`] ends it if the worker dies.
    #[serde(default)]
    guarded: bool,
    /// The worker ended it with itself.
    #[serde(default)]
    ended: bool,
    /// The line its chat gets about it, written down before that is sent. Jobs told in one
    /// line have the same, so what a worker that ends in between leaves is not told again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    line: Option<String>,
}

/// A job that was running when the last worker went.
#[derive(Debug, Clone, PartialEq)]
pub struct Lost {
    path: PathBuf,
    entry: Entry,
    fate: Fate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// It ended with the worker.
    Ended,
    /// It is gone, and nobody saw how it ended.
    Unknown,
    /// Something of it still runs, as far as its process group tells.
    MayRun,
}

struct Store {
    dir: PathBuf,
    /// Two workers with one folder would each take the other's jobs for lost.
    _lock: File,
    files: Mutex<HashMap<String, (PathBuf, Entry)>>,
}

static STORE: OnceLock<Store> = OnceLock::new();

/// Opens the folder `dir` and answers what the last worker left there. Call it before a
/// job can start. Without the folder nothing is remembered, and nothing else changes.
pub async fn open(dir: &Path) -> Vec<Lost> {
    match Store::open(dir).await {
        Ok((store, lost)) => {
            let _ = STORE.set(store);
            lost
        }
        Err(error) => {
            tracing::warn!(dir = %dir.display(), %error, "running jobs are not remembered over a restart");
            Vec::new()
        }
    }
}

/// A job of the chat `session_id` runs now.
pub fn started(record: &JobRecord, session_id: Option<&str>, group: Option<u32>, guarded: bool) {
    if let (Some(store), Some(session_id)) = (STORE.get(), session_id) {
        store.started(record, session_id, group, guarded);
    }
}

/// The job is over. Call it with its final record: one that ended with this worker is kept
/// for the next start.
pub fn ended(record: &JobRecord) {
    if let Some(store) = STORE.get() {
        store.ended(record);
    }
}

impl Store {
    async fn open(dir: &Path) -> std::io::Result<(Self, Vec<Lost>)> {
        fs::create_dir_all(dir)?;
        let lock = File::create(dir.join("lock"))?;
        let until = tokio::time::Instant::now() + LOCK_WITHIN;
        while let Err(error) = lock.try_lock() {
            if tokio::time::Instant::now() >= until {
                return Err(error.into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let left: Vec<PathBuf> = fs::read_dir(dir)?
            .filter_map(|file| Some(file.ok()?.path()))
            .collect();
        // Cut off before it took its place.
        let unfinished = left
            .iter()
            .filter(|path| path.extension() == Some(HALF.as_ref()));
        unfinished.for_each(|path| remove(path));
        let mut lost: Vec<Lost> = left
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(read)
            .collect();
        lost.sort_by(|a, b| {
            let key = |lost: &Lost| (lost.entry.started_at_ms, lost.path.clone());
            key(a).cmp(&key(b))
        });
        let store = Self {
            dir: dir.to_path_buf(),
            _lock: lock,
            files: Mutex::default(),
        };
        Ok((store, lost))
    }

    fn files(&self) -> MutexGuard<'_, HashMap<String, (PathBuf, Entry)>> {
        self.files
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn started(&self, record: &JobRecord, session_id: &str, group: Option<u32>, guarded: bool) {
        let entry = Entry {
            job_id: record.id.clone(),
            session_id: session_id.to_string(),
            program: jobs::program(&record.argv),
            started_at_ms: record.started_at_ms,
            group,
            guarded,
            ended: false,
            line: None,
        };
        let path = self.dir.join(format!("{}.json", uuid::Uuid::new_v4()));
        warn(&entry, write(&path, &entry));
        self.files().insert(entry.job_id.clone(), (path, entry));
    }

    fn ended(&self, record: &JobRecord) {
        let Some((path, entry)) = self.files().remove(&record.id) else {
            return;
        };
        if record.stopped_by == Some(StoppedBy::Restart) {
            let entry = Entry {
                ended: true,
                ..entry
            };
            return warn(&entry, write(&path, &entry));
        }
        remove(&path);
    }
}

/// Whole or not at all: a file that is there already stays until the new one is.
fn write(path: &Path, entry: &Entry) -> std::io::Result<()> {
    let half = path.with_extension(HALF);
    let mut file = File::create(&half)?;
    file.write_all(&serde_json::to_vec(entry)?)?;
    file.sync_all()?;
    fs::rename(&half, path)
}

fn warn(entry: &Entry, written: std::io::Result<()>) {
    if let Err(error) = written {
        tracing::warn!(job_id = %entry.job_id, %error, "a restart would lose this job without a word");
    }
}

fn remove(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        tracing::warn!(path = %path.display(), %error, "could not forget a job that ended");
    }
}

fn read(path: PathBuf) -> Option<Lost> {
    let read = fs::read(&path).ok()?;
    let Ok(entry) = serde_json::from_slice::<Entry>(&read) else {
        // Cut off while it was written.
        remove(&path);
        return None;
    };
    let fate = match entry.ended {
        true => Fate::Ended,
        false if entry.group.is_some_and(crate::exec::host::group_exists) => Fate::MayRun,
        // It ran when the worker died, and the guard ended it.
        false if entry.guarded => Fate::Ended,
        false => Fate::Unknown,
    };
    Some(Lost { path, entry, fate })
}

/// Puts the lost jobs back into the list, ended. Call it before
/// `shell::on-job-finished` is registered.
pub async fn restore(lost: &[Lost]) {
    for lost in lost {
        jobs::put_ended(JobHandle {
            record: record(lost),
            finalized: true,
            child: None,
            host_pid: None,
            background: None,
            origin: Origin::default(),
        })
        .await;
    }
}

fn record(lost: &Lost) -> JobRecord {
    let ended = lost.fate == Fate::Ended;
    let note = match lost.fate {
        Fate::Ended => "The shell worker restarted, and this command ended with it.",
        Fate::Unknown => {
            "The shell worker restarted while this command ran. How it ended is not known."
        }
        Fate::MayRun => {
            "The shell worker restarted and lost track of this command. It may still be running."
        }
    };
    JobRecord {
        id: lost.entry.job_id.clone(),
        argv: vec![lost.entry.program.clone()],
        started_at_ms: lost.entry.started_at_ms,
        finished_at_ms: Some(jobs::now_ms()),
        status: if ended {
            JobStatus::Killed
        } else {
            JobStatus::Failed
        },
        exit_code: None,
        stdout: String::new(),
        stderr: format!("{note} Its output is lost."),
        stdout_truncated: true,
        stderr_truncated: true,
        stopped_by: Some(StoppedBy::Restart),
    }
}

/// Writes one line into each chat that lost a command, and forgets the jobs after it. What
/// could not be said is tried again at the next start.
pub async fn tell(calls: Arc<dyn CallFwd>, lost: Vec<Lost>) {
    // What an earlier start has said, and could not forget, is a line of its own.
    let mut chats: BTreeMap<(String, Option<String>), Vec<Lost>> = BTreeMap::new();
    for lost in lost {
        let line = (lost.entry.session_id.clone(), lost.entry.line.clone());
        chats.entry(line).or_default().push(lost);
    }
    for attempt in 1..=TELL_TRIES {
        let mut again = BTreeMap::new();
        for ((session_id, said), mut lost) in chats {
            let entry_id = match name_line(&mut lost) {
                Ok(entry_id) => entry_id,
                Err(error) => {
                    tracing::warn!(%session_id, %error, "a line about lost commands waits until it can be written down");
                    again.insert((session_id, said), lost);
                    continue;
                }
            };
            let line = line(&session_id, &entry_id, &lost);
            match calls.call("session::append", line).await {
                // Deleted since: there is nobody to tell.
                Err(error) if !error.to_string().contains("session/not_found") => {
                    if attempt == TELL_TRIES {
                        tracing::warn!(%session_id, %error, "could not say which commands a restart lost");
                    }
                    again.insert((session_id, Some(entry_id)), lost);
                }
                _ => lost.iter().for_each(|lost| remove(&lost.path)),
            }
        }
        if again.is_empty() {
            return;
        }
        chats = again;
        tokio::time::sleep(TELL_AGAIN).await;
    }
}

/// The entry id of the one line about `lost`, the same each time it is tried, also after
/// another restart.
fn name_line(lost: &mut [Lost]) -> std::io::Result<String> {
    let said = lost.first().and_then(|lost| lost.entry.line.clone());
    if let Some(entry_id) = said {
        return Ok(entry_id);
    }
    let first = lost.first().and_then(|lost| lost.path.file_stem());
    let id = first.unwrap_or_default().to_string_lossy();
    let entry_id = format!("e_lost_{id}");
    for lost in lost.iter() {
        let entry = Entry {
            line: Some(entry_id.clone()),
            ..lost.entry.clone()
        };
        write(&lost.path, &entry)?;
    }
    for lost in lost {
        lost.entry.line = Some(entry_id.clone());
    }
    Ok(entry_id)
}

fn line(session_id: &str, entry_id: &str, lost: &[Lost]) -> serde_json::Value {
    json!({
        "session_id": session_id,
        "entry_id": entry_id,
        "custom": {
            "custom_type": "notice",
            "data": { "reason": "command_lost", "message": words(lost) },
        },
    })
}

fn words(lost: &[Lost]) -> String {
    let named = |fate: Fate| -> Option<(String, bool)> {
        let of = lost.iter().filter(|lost| lost.fate == fate);
        let names: Vec<&str> = of.map(|lost| lost.entry.program.as_str()).collect();
        let (last, before) = names.split_last()?;
        Some(match before {
            [] => (last.to_string(), false),
            _ => (format!("{} and {last}", before.join(", ")), true),
        })
    };
    let ended = named(Fate::Ended)
        .map(|(names, _)| format!("The shell worker restarted, and {names} ended with it."));
    let unknown = named(Fate::Unknown).map(|(names, several)| {
        let they = if several { "they" } else { "it" };
        format!("The shell worker restarted while {names} ran. How {they} ended is not known.")
    });
    let may_run = named(Fate::MayRun).map(|(names, _)| {
        format!("The shell worker restarted and lost track of {names}, which may still be running.")
    });
    let said: Vec<String> = [ended, unknown, may_run].into_iter().flatten().collect();
    said.join(" ")
}

#[cfg(test)]
#[path = "lost_jobs_tests.rs"]
mod tests;
