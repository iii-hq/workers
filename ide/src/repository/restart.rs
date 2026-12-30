//! What a worker that starts finds of the clones of the one before it.

use std::io;
use std::time::Duration;

use super::clones::{Clones, Entry, How};
use super::note;
use super::place::{self, Made};
use crate::jobs::now_ms;

/// What ended longer ago is forgotten at the next start.
pub(super) const REMEMBERED_MS: u64 = 30 * 24 * 60 * 60 * 1000;

impl Clones {
    /// For the worker's start, once: a record that cannot be read is in no
    /// list, and nothing of it is deleted by guess. So the person is told.
    pub fn name_unreadable(&self) {
        for (note, error) in note::unreadable(&self.0.dir) {
            let note = note.display();
            tracing::warn!(
                %note,
                %error,
                "a clone was noted here, but the note cannot be read, so the clone is in no list. \
                 If it was not done, a folder .iii-cloning-… is left beside where it was to go: \
                 delete that and the note by hand"
            );
        }
    }

    /// For the worker's start: reads what is noted. What was running when a
    /// worker died is interrupted now, or done when only the last note was
    /// missing. Gives what is to be deleted, and whether another worker that
    /// still ends has some of it.
    pub fn read_back(&self) -> (Vec<(String, Made)>, bool) {
        let (mut left, mut busy) = (Vec::new(), false);
        let dir = &self.0.dir;
        for mut record in note::all(dir) {
            let id = record.status.id.clone();
            if self.entries().contains_key(&id) {
                continue;
            }
            let long_ago = now_ms().saturating_sub(REMEMBERED_MS);
            let old = record.status.ended_at.is_some_and(|at| at < long_ago);
            if old && record.made.is_none() {
                if let Err(error) = note::forget(dir, &id) {
                    tracing::warn!(%id, %error, "the note of an old clone could not be deleted");
                }
                continue;
            }
            if record.status.state.is_active() {
                // Without the lock another worker can still be at it.
                let _held = match note::lock(dir, &id) {
                    Ok(held) => held,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        busy = true;
                        continue;
                    }
                    Err(error) => {
                        tracing::warn!(%id, %error, "whether a clone still runs cannot be told");
                        continue;
                    }
                };
                // It can have ended since the notes were read.
                let Ok(now) = note::one(dir, &id) else {
                    note::unlock(dir, &id);
                    continue;
                };
                record = now;
                if record.status.state.is_active() {
                    note::ended_without_us(&mut record);
                    if let Err(error) = note::save(dir, &record) {
                        tracing::warn!(%id, %error, "how a clone ended could not be noted");
                    }
                }
                note::unlock(dir, &id);
            }
            left.extend(record.made.clone().map(|made| (id.clone(), made)));
            let status = record.status.clone();
            self.entries().insert(id, Entry { record, stop: None });
            self.0.feed.tell(&status, true);
        }
        (left, busy)
    }

    /// Deletes what [`Self::read_back`] gave, and reads again for as long as
    /// another worker has some.
    pub async fn clear(self, mut left: Vec<(String, Made)>, mut busy: bool) {
        loop {
            for (id, made) in left {
                match place::delete(made.clone()).await {
                    Ok(()) => {
                        let _ = self.change(&id, How::Kept, |entry| {
                            // Unless it was started again meanwhile.
                            if entry.record.made.as_ref() == Some(&made) {
                                entry.record.made = None;
                            }
                        });
                    }
                    Err(error) => {
                        tracing::warn!(%id, %error, "what is left of a clone stays for now")
                    }
                }
            }
            if !busy {
                return;
            }
            tokio::time::sleep(Duration::from_secs(5)).await;
            (left, busy) = self.read_back();
        }
    }
}
