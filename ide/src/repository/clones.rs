// Follows T3 Code's ProjectCloneTracker. Copyright (c) 2026 T3 Tools Inc.
// Used under the MIT License: https://opensource.org/license/mit

//! The clones of this worker: which there are, how far each is, and what is
//! left of them after a stop, a failure or a crash.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::InvocationCtx;
use tokio::sync::{Semaphore, watch};

use super::account::Account;
use super::address::Address;
use super::asker::only_the_person;
use super::event::Feed;
use super::follow::Stop;
use super::guard::Through;
use super::hosts;
use super::note::{self, Record};
use super::place;
use super::relay::Calls;
use super::status::{
    CloneRequest, CloneResponse, CloneStatus, ForgetResponse, State, StatusRequest, StatusResponse,
};
use super::work::Work;
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::jobs::now_ms;
use crate::worktree::list::refuse;

/// So many run at once; the others wait in line.
const AT_ONCE: usize = 3;
/// Git and what it started are killed, and the folder is deleted.
const ENDING: Duration = Duration::from_secs(20);

pub(super) struct Entry {
    pub(super) record: Record,
    /// Says that it is to stop. Closed when it has ended.
    pub(super) stop: Option<Arc<watch::Sender<Option<Stop>>>>,
}

/// Who gets to know of a change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum How {
    /// Everybody, unless something was told just before.
    Told,
    /// Everybody at once, and it is on the disk before anything else happens.
    Kept,
    /// Only the disk.
    Noted,
}

pub(super) struct Inner {
    /// This worker's data folder.
    own: PathBuf,
    /// Records, one file each, in there.
    pub(super) dir: PathBuf,
    entries: Mutex<HashMap<String, Entry>>,
    pub(super) line: Arc<Semaphore>,
    pub(super) feed: Feed,
    pub(super) calls: Arc<dyn Calls>,
}

#[derive(Clone)]
pub struct Clones(pub(super) Arc<Inner>);

impl Clones {
    /// `own` is this worker's data folder.
    pub fn new(own: PathBuf, feed: Feed, calls: Arc<dyn Calls>) -> Self {
        Self(Arc::new(Inner {
            dir: own.join("clones"),
            own,
            entries: Mutex::new(HashMap::new()),
            line: Arc::new(Semaphore::new(AT_ONCE)),
            feed,
            calls,
        }))
    }

    pub(super) fn entries(&self) -> MutexGuard<'_, HashMap<String, Entry>> {
        let entries = self.0.entries.lock();
        entries.unwrap_or_else(PoisonError::into_inner)
    }

    /// `shell::repository::clone`: with the login git has on this computer,
    /// or none.
    pub async fn start(
        &self,
        req: CloneRequest,
        cfg: Arc<ShellConfig>,
    ) -> Result<CloneResponse, FsError> {
        self.start_through(req, cfg, None).await
    }

    /// The same for every way there is to a repository.
    pub(super) async fn start_through(
        &self,
        req: CloneRequest,
        cfg: Arc<ShellConfig>,
        through: Option<Through>,
    ) -> Result<CloneResponse, FsError> {
        self.start_as(req, cfg, through, None).await
    }

    pub(super) async fn start_as(
        &self,
        req: CloneRequest,
        cfg: Arc<ShellConfig>,
        through: Option<Through>,
        account: Option<Account>,
    ) -> Result<CloneResponse, FsError> {
        let address = Address::parse(&req.url)?;
        hosts::typed(&address, &cfg).map_err(refuse)?;
        // First of all: the folder is taken by the very clone a second call
        // asks for.
        if let Some(clone) = same_key(&self.entries(), &req)? {
            return Ok(clone);
        }
        let target = place::target(&req.path, &cfg, &self.0.own)?;
        if let Some(clone) = self.checked(&req, &address, &target, &cfg).await? {
            return Ok(clone);
        }

        let id = format!("clone-{}", uuid::Uuid::new_v4().simple());
        let now = now_ms();
        let status = CloneStatus {
            id: id.clone(),
            url: address.to_string(),
            login_removed: address.login_removed,
            path: target.to_string_lossy().into_owned(),
            older_files_later: req.older_files_later,
            account,
            state: State::Waiting,
            revision: 1,
            stage: None,
            percent: None,
            received_bytes: None,
            bytes_per_second: None,
            heard_at: now,
            started_at: now,
            ended_at: None,
            failure: None,
            found: None,
        };
        let (stop, stopped) = watch::channel(None);
        let held = {
            let mut entries = self.entries();
            // Another call can have come in between.
            if let Some(clone) = same_key(&entries, &req)? {
                return Ok(clone);
            }
            not_yet(&entries, &target)?;
            let record = Record {
                status: status.clone(),
                key: req.key,
                made: None,
            };
            // Held until how it ended is noted: another worker that starts
            // meanwhile does not take it for interrupted.
            let held = note::lock(&self.0.dir, &id).map_err(unsaved)?;
            note::save(&self.0.dir, &record).map_err(unsaved)?;
            let stop = Some(Arc::new(stop));
            entries.insert(id.clone(), Entry { record, stop });
            held
        };
        self.0.feed.tell(&status, true);
        let work = Work {
            id,
            address,
            cfg,
            through,
            stop: stopped,
            held: Some(held),
        };
        tokio::spawn(self.clone().work(work));
        Ok(CloneResponse {
            clone: status,
            created: true,
        })
    }

    /// That the clone can start, or the one that a call with the same key
    /// made: that can have filled the folder since this one looked.
    async fn checked(
        &self,
        req: &CloneRequest,
        address: &Address,
        target: &Path,
        cfg: &ShellConfig,
    ) -> Result<Option<CloneResponse>, FsError> {
        match place::check(address, target, cfg).await {
            Ok(()) => Ok(None),
            Err(refused) => same_key(&self.entries(), req)?.ok_or(refused).map(Some),
        }
    }

    /// `shell::repository::status`.
    pub fn status(&self, req: &StatusRequest) -> Result<StatusResponse, FsError> {
        let entries = self.entries();
        let mut clones: Vec<CloneStatus> = match &req.id {
            Some(id) => vec![known(&entries, id)?.record.status.clone()],
            None => entries.values().map(|e| e.record.status.clone()).collect(),
        };
        clones.sort_by_key(|clone| std::cmp::Reverse(clone.started_at));
        Ok(StatusResponse { clones })
    }

    fn one(&self, id: &str) -> Result<CloneStatus, FsError> {
        Ok(known(&self.entries(), id)?.record.status.clone())
    }

    /// `shell::repository::stop`: answers once git has ended and its folder is
    /// gone. One that has ended stays as it is. An error when that takes long.
    pub async fn stop(&self, id: &str) -> Result<CloneStatus, FsError> {
        let stop = known(&self.entries(), id)?.stop.clone();
        if let Some(stop) = stop {
            let _ = stop.send(Some(Stop::Asked));
            if tokio::time::timeout(ENDING, stop.closed()).await.is_err() {
                let message = "the clone was told to stop, but what it fetched is still being \
                               deleted: its status says when that is done";
                return Err(FsError::new("S216", message));
            }
        }
        self.one(id)
    }

    /// `shell::repository::retry`: the same clone once more, from the start.
    /// One with an account is for whoever may start such a one.
    pub async fn retry(
        &self,
        id: &str,
        cfg: Arc<ShellConfig>,
        call: Option<&InvocationCtx>,
    ) -> Result<CloneStatus, FsError> {
        if self.one(id)?.account.is_some() {
            only_the_person(&*self.0.calls, call).await?;
        }
        self.retry_through(id, cfg, None).await
    }

    /// Like [`Self::start_through`].
    pub(super) async fn retry_through(
        &self,
        id: &str,
        cfg: Arc<ShellConfig>,
        through: Option<Through>,
    ) -> Result<CloneStatus, FsError> {
        let status = self.one(id)?;
        let address = Address::parse(&status.url)?;
        hosts::typed(&address, &cfg).map_err(refuse)?;
        let target = place::target(&status.path, &cfg, &self.0.own)?;
        if !status.state.is_active() && status.state != State::Done {
            place::check(&address, &target, &cfg).await?;
        }
        let (stop, stopped) = watch::channel(None);
        let (status, held) = {
            let mut entries = self.entries();
            let state = known(&entries, id)?.record.status.state;
            if state.is_active() || state == State::Done {
                return Err(refuse(
                    "only a clone that failed or was stopped starts again",
                ));
            }
            not_yet(&entries, &target)?;
            let held = note::lock(&self.0.dir, id).map_err(unsaved)?;
            let entry = entries.get_mut(id).ok_or_else(|| unknown(id))?;
            // Only once it is noted: nobody would work on it otherwise.
            let mut record = entry.record.clone();
            let status = &mut record.status;
            (status.state, status.revision) = (State::Waiting, status.revision + 1);
            (status.failure, status.found, status.ended_at) = (None, None, None);
            (status.started_at, status.heard_at) = (now_ms(), now_ms());
            status.now_at(None);
            note::save(&self.0.dir, &record).map_err(unsaved)?;
            let status = record.status.clone();
            (entry.record, entry.stop) = (record, Some(Arc::new(stop)));
            (status, held)
        };
        self.0.feed.tell(&status, true);
        let work = Work {
            id: id.to_string(),
            address,
            cfg,
            through,
            stop: stopped,
            held: Some(held),
        };
        tokio::spawn(self.clone().work(work));
        Ok(status)
    }

    /// `shell::repository::forget`: takes it off the list. The folder of one
    /// that is done stays.
    pub async fn forget(&self, id: &str) -> Result<ForgetResponse, FsError> {
        let running = || refuse("this clone is still running: stop it first");
        let made = match self.entries().get(id) {
            None => return Ok(ForgetResponse { forgotten: false }),
            Some(entry) if entry.record.status.state.is_active() => return Err(running()),
            Some(entry) => entry.record.made.clone(),
        };
        if let Some(made) = made {
            let left = place::delete(made).await;
            left.map_err(|e| FsError::new("S216", format!("what is left of it stays: {e}")))?;
        }
        let forgotten = {
            let mut entries = self.entries();
            let entry = entries.get(id);
            // It can have been started again meanwhile.
            if entry.is_some_and(|entry| entry.record.status.state.is_active()) {
                return Err(running());
            }
            // Or the next start would have it again.
            note::forget(&self.0.dir, id)
                .map_err(|e| FsError::new("S216", format!("it stays on the list: {e}")))?;
            entries.remove(id).is_some()
        };
        self.0.feed.forget(id);
        Ok(ForgetResponse { forgotten })
    }

    /// For the worker's end: stops everything, so that nothing is left.
    pub async fn close(&self) {
        let running: Vec<_> = self
            .entries()
            .values()
            .filter_map(|e| e.stop.clone())
            .collect();
        for stop in &running {
            let _ = stop.send(Some(Stop::Closing));
        }
        let ended = async {
            for stop in &running {
                stop.closed().await;
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(5), ended).await;
    }

    /// Changes a clone, and tells of it as `how` says.
    pub(super) fn change(
        &self,
        id: &str,
        how: How,
        change: impl FnOnce(&mut Entry),
    ) -> io::Result<()> {
        let (status, saved) = {
            let mut entries = self.entries();
            let Some(entry) = entries.get_mut(id) else {
                return Err(io::Error::other("the clone was forgotten"));
            };
            change(entry);
            entry.record.status.revision += 1;
            let saved = if how == How::Told {
                Ok(())
            } else {
                note::save(&self.0.dir, &entry.record)
            };
            (entry.record.status.clone(), saved)
        };
        if how != How::Noted {
            self.0.feed.tell(&status, how == How::Kept);
        }
        saved
    }
}

fn unknown(id: &str) -> FsError {
    FsError::new("S211", format!("there is no clone {id}"))
}

fn known<'a>(entries: &'a HashMap<String, Entry>, id: &str) -> Result<&'a Entry, FsError> {
    entries.get(id).ok_or_else(|| unknown(id))
}

fn same_key(
    entries: &HashMap<String, Entry>,
    req: &CloneRequest,
) -> Result<Option<CloneResponse>, FsError> {
    let Some(key) = &req.key else {
        return Ok(None);
    };
    let mut entries = entries.values();
    let Some(entry) = entries.find(|entry| entry.record.key.as_ref() == Some(key)) else {
        return Ok(None);
    };
    let clone = entry.record.status.clone();
    let same = |a: &str, b: &str| {
        let (a, b) = (Address::parse(a).ok(), Address::parse(b).ok());
        matches!((a, b), (Some(a), Some(b)) if a.same_as(&b))
    };
    if !same(&clone.url, &req.url) {
        return Err(refuse(
            "this key belongs to the clone of another repository",
        ));
    }
    Ok(Some(CloneResponse {
        clone,
        created: false,
    }))
}

fn not_yet(entries: &HashMap<String, Entry>, target: &Path) -> Result<(), FsError> {
    let path = target.to_string_lossy();
    let taken = entries.values().map(|entry| &entry.record.status);
    if taken
        .into_iter()
        .any(|s| s.state.is_active() && s.path == path)
    {
        let message = format!("{path} is where another clone goes already");
        return Err(FsError::new("S213", message));
    }
    Ok(())
}

fn unsaved(e: io::Error) -> FsError {
    FsError::new("S216", format!("the clone could not be noted: {e}"))
}

#[cfg(test)]
#[path = "clones_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "limits_tests.rs"]
mod limits_tests;

#[cfg(test)]
#[path = "hostile_tests.rs"]
mod hostile_tests;
