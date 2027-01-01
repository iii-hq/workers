//! One attempt at a clone, from its place in line to its last note.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::address::Address;
use super::clones::{Clones, How};
use super::failure::{Failure, Reason};
use super::follow::{Stopped, interrupted, room, stopped};
use super::guard::Through;
use super::note;
use super::place::{self, Made};
use super::process::Process;
use super::progress::{Progress, Stage, step};
use super::relay::Relay;
use super::run::{Job, run};
use super::status::State;
use crate::config::ShellConfig;
use crate::jobs::now_ms;

/// What one attempt needs.
pub(super) struct Work {
    pub id: String,
    pub address: Address,
    pub cfg: Arc<ShellConfig>,
    pub through: Option<Through>,
    pub stop: Stopped,
    /// The system's lock on this clone.
    pub held: Option<fs::File>,
}

impl Clones {
    pub(super) async fn work(self, mut work: Work) {
        let id = work.id.clone();
        let result = self.attempt(&mut work).await;
        self.ended(&id, result, work.held.take());
        // Whoever waits for its end waits until `work.stop` goes, here.
    }

    /// All of it under one lock: whoever sees that it ended can start it again
    /// at once, and that one gets its own `stop` and its own system lock.
    fn ended(&self, id: &str, result: Result<(), Failure>, held: Option<fs::File>) {
        let status = {
            let mut entries = self.entries();
            let Some(entry) = entries.get_mut(id) else {
                return;
            };
            let status = &mut entry.record.status;
            status.revision += 1;
            status.ended_at = Some(now_ms());
            status.now_at(None);
            match result {
                Ok(()) => {
                    (status.state, status.failure) = (State::Done, None);
                    // Only now: with it a restart knows that the clone is whole.
                    entry.record.made = None;
                }
                Err(failure) => {
                    status.state = match failure.reason {
                        Reason::Stopped => State::Stopped,
                        Reason::Interrupted => State::Interrupted,
                        _ => State::Failed,
                    };
                    status.found = None;
                    status.failure = Some(failure);
                }
            }
            if let Err(error) = note::save(&self.0.dir, &entry.record) {
                // The next start finds it running, looks, and says how it ended.
                tracing::warn!(%id, %error, "how a clone ended could not be noted");
            }
            // After the note: another worker would take it for interrupted.
            note::unlock(&self.0.dir, id);
            drop(held);
            entry.stop = None;
            entry.record.status.clone()
        };
        self.0.feed.tell(&status, true);
    }

    async fn attempt(&self, work: &mut Work) -> Result<(), Failure> {
        let Work {
            id,
            address,
            cfg,
            through,
            stop,
            ..
        } = work;
        let (id, address, cfg): (&str, &Address, &ShellConfig) = (id, address, cfg);
        let _turn = tokio::select! {
            biased;
            why = stopped(stop) => return Err(why),
            turn = self.0.line.clone().acquire_owned() => turn.map_err(Failure::failed)?,
        };
        let (target, older_files_later, account, left) = {
            let entries = self.entries();
            let entry = entries.get(id).ok_or_else(interrupted)?;
            let status = &entry.record.status;
            let target = PathBuf::from(&status.path);
            let (later, account) = (status.older_files_later, status.account.clone());
            (target, later, account, entry.record.made.clone())
        };
        // From the last time, when it could not be deleted.
        if let Some(left) = left {
            place::delete(left).await.map_err(Failure::failed)?;
        }
        // It can have waited for long.
        let parent = target.parent().unwrap_or(&target);
        room(parent, cfg)?;
        if !place::is_free(&target) {
            return Err(Failure::taken());
        }

        let mut made = Made::planned(&target);
        self.change(id, How::Kept, |entry| {
            entry.record.made = Some(made.clone());
            entry.record.status.state = State::Running;
            entry.record.status.now_at(Some(step(Stage::Connecting)));
        })
        .map_err(Failure::failed)?;
        let result = match made.make() {
            Err(e) => Err(Failure::failed(e)),
            Ok(()) => {
                let noted = self.change(id, How::Noted, |entry| {
                    entry.record.made = Some(made.clone());
                });
                match noted {
                    Err(e) => Err(Failure::failed(e)),
                    Ok(()) => {
                        let job = Job {
                            address,
                            made: &made,
                            older_files_later,
                            cfg,
                            through: through.as_ref(),
                        };
                        // Only now that it is its turn: a relay nobody uses
                        // closes soon.
                        let relay = match account {
                            Some(account) => {
                                self.way_in(id, address, account, stop).await.map(Some)
                            }
                            None => Ok(None),
                        };
                        match relay {
                            Ok(relay) => self.fill(id, &job, relay, &target, stop).await,
                            Err(why) => Err(why),
                        }
                    }
                }
            }
        };
        if result.is_err() {
            match place::delete(made).await {
                // Ended, and nothing beside it any more.
                Ok(()) => {
                    let _ = self.change(id, How::Noted, |entry| entry.record.made = None);
                }
                Err(error) => tracing::warn!(%id, %error, "what is left of a clone stays for now"),
            }
        }
        result
    }

    async fn fill(
        &self,
        id: &str,
        job: &Job<'_>,
        relay: Option<Relay>,
        target: &Path,
        stop: &mut Stopped,
    ) -> Result<(), Failure> {
        let tell = |progress: Progress| {
            let _ = self.change(id, How::Told, |entry| {
                entry.record.status.now_at(Some(progress));
            });
        };
        let note = |git: Process| {
            self.change(id, How::Noted, |entry| {
                if let Some(made) = &mut entry.record.made {
                    made.git = Some(git);
                }
            })
        };
        let found = run(job, relay, &tell, &note, stop).await?;
        // Noted before the rename: a restart right after it finds this.
        self.change(id, How::Noted, |entry| {
            entry.record.status.found = Some(found);
        })
        .map_err(Failure::failed)?;
        job.made.finish(target, job.cfg).map_err(|e| match e.code {
            "S213" => Failure::taken(),
            _ => Failure::failed(e.message),
        })
    }
}
