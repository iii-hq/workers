//! `system::trouble` and `system::on-trouble`: the judge's verdict on each
//! sample (see [`crate::trouble`]), told when a trouble begins or ends, and
//! who uses the most (see [`crate::users`]).
//!
//! - The judge runs with the sampler, at its idle cadence too: observing
//!   `system::on-trouble` makes the worker sample no faster.
//! - Processes are scanned only while memory or CPU is short and somebody
//!   asks: an observer, every 30 seconds, or a call. The verdict does not wait
//!   for that: it goes out first, and once more with who uses the most.
//! - A new observer gets the verdict at once, also when all is well.
//! - What could not be told, because the engine was away, is told when it is
//!   back. A connection can be dead for a while before that shows, so the end
//!   of a trouble is told a second time.

mod delivery;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::runtime::IIIConnectionState;
use iii_sdk::{CallRequest, Dispatch, IIIClient};
use serde_json::json;
use tokio::sync::Notify;

use self::delivery::Delivery;
use crate::model::{Trouble, TroubleEvent, TroubleKind, TroublePhase, User};
use crate::platform::ProcScanner;
use crate::procs::Table;
use crate::roster::Roster;
use crate::sampler::now_ms;
use crate::streams::FIRST_DELTA;
use crate::trouble::{Figures, Judge};
use crate::users::{heaviest, users};

pub const TROUBLE_FN: &str = "system::trouble";
pub const ON_TROUBLE_FN: &str = "system::on-trouble";

/// How long the list of the heaviest is kept while a trouble lasts, and how
/// often its figures are told.
const EVERY: Duration = Duration::from_secs(30);
/// How long the engine may take to name its workers.
const ROSTER_WAIT: Duration = Duration::from_secs(5);
/// How long the engine may take to accept an event. One that came through
/// after all is told again, with the same id.
const TELL_WAIT: Duration = Duration::from_secs(5);
/// How long to wait for the engine to be back.
const RETRY: Duration = Duration::from_secs(1);
/// When the end of a trouble is told again: later than a dead connection
/// takes to be noticed.
const OVER_AGAIN: Duration = Duration::from_secs(90);
/// How long a scan may take. One that waits for a stuck process goes on
/// alone, and nobody is named until it is through.
const SCAN_WAIT: Duration = Duration::from_secs(5);

struct Scan {
    /// `None` while a scan has it.
    procs: Option<ProcScanner>,
    roster: Roster,
}

#[derive(Default)]
struct Observers {
    /// How many were added so far.
    added: u64,
    waiting: HashMap<String, Delivery>,
    active: HashMap<String, Delivery>,
}

/// The troubles, their observers and the scanner that names the heaviest.
pub struct Watch {
    judge: Mutex<Judge>,
    observers: Mutex<Observers>,
    wake: Notify,
    /// The users as last found.
    users: Mutex<Option<(Instant, Vec<User>)>>,
    scan: tokio::sync::Mutex<Scan>,
    /// A scan is running, perhaps one nobody waits for any more.
    scanning: Arc<AtomicBool>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Clears the flag when the work ends, however it ends.
struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

async fn until(at: Option<Instant>) {
    match at {
        Some(at) => tokio::time::sleep_until(at.into()).await,
        None => std::future::pending().await,
    }
}

/// Whether a list of processes says anything about it.
fn has_users(trouble: &Trouble) -> bool {
    trouble.kind != TroubleKind::Disk
}

impl Watch {
    pub fn new(procs: ProcScanner, roster: Roster) -> Arc<Self> {
        Arc::new(Self {
            judge: Mutex::default(),
            observers: Mutex::default(),
            wake: Notify::new(),
            users: Mutex::default(),
            scan: tokio::sync::Mutex::new(Scan {
                procs: Some(procs),
                roster,
            }),
            scanning: Arc::default(),
        })
    }

    /// No scan starts until the answer is dropped: a test sees what is told
    /// without one.
    pub async fn hold_scans(&self) -> impl Sized {
        self.scan.lock().await
    }

    /// Judges a sample; the sampler calls it with each one.
    pub fn judge(&self, figures: &Figures) {
        if lock(&self.judge).judge(figures) {
            self.wake.notify_one();
        }
    }

    pub fn observer_added(&self, id: &str) {
        let troubles = lock(&self.judge).troubles().to_vec();
        let mut observers = lock(&self.observers);
        observers.added += 1;
        let delivery = Delivery::new(observers.added, &troubles);
        observers.waiting.insert(id.to_string(), delivery);
    }

    pub fn observer_accepted(&self, id: &str) {
        let mut observers = lock(&self.observers);
        if let Some(delivery) = observers.waiting.remove(id) {
            observers.active.entry(id.to_string()).or_insert(delivery);
            drop(observers);
            self.wake.notify_one();
        }
    }

    pub fn observer_removed(&self, id: &str) {
        let mut observers = lock(&self.observers);
        observers.waiting.remove(id);
        observers.active.remove(id);
    }

    fn explains(&self) -> bool {
        lock(&self.judge).troubles().iter().any(has_users)
    }

    /// The users as last found, unless that is too long ago.
    fn recent(&self) -> Option<Vec<User>> {
        lock(&self.users)
            .as_ref()
            .filter(|(at, _)| at.elapsed() < EVERY)
            .map(|(_, users)| users.clone())
    }

    fn verdict(&self, users: &[User]) -> TroubleEvent {
        let mut troubles = lock(&self.judge).troubles().to_vec();
        for trouble in &mut troubles {
            trouble.users = heaviest(users, trouble.kind);
        }
        TroubleEvent::current(now_ms(), troubles)
    }

    /// The troubles now, with who uses the most.
    pub async fn now(&self, iii: &IIIClient) -> TroubleEvent {
        let users = if self.explains() {
            self.users(iii).await
        } else {
            Vec::new()
        };
        // Judged after the scan: it takes a second, and a trouble may be over.
        self.verdict(&users)
    }

    /// Runs `work` off the thread the sampler runs on: reading `/proc` can wait
    /// for a process that is itself stuck. `None` when it takes too long.
    async fn off_thread<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        self.scanning.store(true, Ordering::SeqCst);
        let running = Running(self.scanning.clone());
        let task = tokio::task::spawn_blocking(move || {
            let _running = running;
            work()
        });
        tokio::time::timeout(SCAN_WAIT, task).await.ok()?.ok()
    }

    /// Every user, from a scan at most [`EVERY`] old. Callers that come
    /// together share one scan. Nobody, when it cannot be told apart whose a
    /// process is, or a scan hangs.
    async fn users(&self, iii: &IIIClient) -> Vec<User> {
        let mut scan = self.scan.lock().await;
        if let Some(users) = self.recent() {
            return users;
        }
        if self.scanning.load(Ordering::SeqCst) {
            return Vec::new();
        }
        let mut procs = scan.procs.take().unwrap_or_default();
        let first = self.off_thread(move || {
            let mut table = Table::default();
            procs.scan(&mut table.procs);
            table.measure(Instant::now());
            (procs, table)
        });
        let Some((mut procs, mut table)) = first.await else {
            return Vec::new();
        };
        tokio::time::sleep(FIRST_DELTA).await;
        let second = self.off_thread(move || {
            procs.scan(&mut table.procs);
            table.measure(Instant::now());
            // Right after the scan: a compiler run is gone a moment later,
            // and its chat and full name with it.
            let mut chats = HashMap::new();
            let mut names = Vec::with_capacity(table.procs.len());
            for p in &table.procs {
                if p.rss > 0
                    && let Some(chat) = procs.chat(p.pid)
                {
                    chats.insert(p.pid, chat);
                }
                names.push(procs.name(p));
            }
            (procs, table, chats, names)
        });
        let Some((procs, table, chats, names)) = second.await else {
            return Vec::new();
        };
        scan.procs = Some(procs);
        scan.roster.retry_unanswered();
        let alive = |pid: u32| table.find(pid).is_some();
        let members = tokio::time::timeout(ROSTER_WAIT, scan.roster.members(iii, alive)).await;
        // Without every worker, one of them would pass for a foreign program.
        let Some(members) = members.ok().flatten() else {
            return Vec::new();
        };
        if scan.roster.incomplete() {
            return Vec::new();
        }
        let found = users(&table, &members, &chats, |i| names[i].clone());
        *lock(&self.users) = Some((Instant::now(), found.clone()));
        found
    }

    /// Waits for the engine's answer: a call that stays in this process would
    /// succeed while the engine is away. The answer is this worker's own, never
    /// an observer's, so a failure means the engine, and the rest can wait too.
    async fn tell(&self, iii: &IIIClient, current: &TroubleEvent, scan: bool) -> bool {
        let now = Instant::now();
        let due: Vec<_> = lock(&self.observers)
            .active
            .iter()
            .filter_map(|(id, delivery)| {
                let event = delivery.event(current, now)?;
                // Regular figures can wait for the scan. News and a first
                // verdict go out at once.
                if scan && !delivery.first && event.phase == TroublePhase::Ongoing {
                    return None;
                }
                Some((id.clone(), delivery.number, event))
            })
            .collect();
        for (id, number, event) in due {
            match lock(&self.observers).active.get_mut(&id) {
                Some(delivery) if delivery.number == number => delivery.sending(&event),
                _ => continue,
            }
            let request = CallRequest::new(ON_TROUBLE_FN, json!(event))
                .metadata(json!({ "for_observer": id }))
                .dispatch(Dispatch::Remote)
                .timeout(TELL_WAIT);
            if let Err(error) = iii.call(request).await {
                tracing::debug!(%error, "could not tell about trouble");
                return false;
            }
            if let Some(delivery) = lock(&self.observers).active.get_mut(&id)
                && delivery.number == number
            {
                delivery.told(&event, Instant::now());
                if scan {
                    // The beginning got through. The scan adds users to the
                    // same shortage, now ongoing, with the same id.
                    delivery.figures = Some(now);
                }
            }
        }
        true
    }

    async fn again(&self) {
        tokio::time::sleep(RETRY).await;
        self.wake.notify_one();
    }

    /// The loop. Runs until the task is aborted.
    pub async fn run(self: Arc<Self>, iii: IIIClient) {
        loop {
            let next = lock(&self.observers)
                .active
                .values()
                .filter_map(Delivery::next)
                .min();
            tokio::select! {
                () = until(next) => {}
                () = self.wake.notified() => {}
            }
            if lock(&self.observers).active.is_empty() {
                continue;
            }
            if iii.get_connection_state() != IIIConnectionState::Connected {
                self.again().await;
                continue;
            }
            let recent = self.recent();
            let current = self.verdict(recent.as_deref().unwrap_or_default());
            let scan = recent.is_none() && current.troubles.iter().any(has_users);
            if !self.tell(&iii, &current, scan).await {
                self.again().await;
                continue;
            }
            if scan && !lock(&self.observers).active.is_empty() {
                let event = self.now(&iii).await;
                if !self.tell(&iii, &event, false).await {
                    self.again().await;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TroublePhase::*;
    use crate::trouble::VolumeLeft;

    fn disks(at: i64, mounts: &[&str]) -> TroubleEvent {
        let mut judge = Judge::default();
        judge.judge(&Figures {
            at,
            volumes: mounts
                .iter()
                .map(|mount| VolumeLeft {
                    mount: mount.to_string(),
                    available: 1,
                    total: 1_000,
                })
                .collect(),
            ..Figures::default()
        });
        TroubleEvent::current(at, judge.troubles().to_vec())
    }

    #[test]
    fn a_new_observer_gets_the_shortage_as_it_is_now() {
        let now = Instant::now();
        let full = disks(10, &["/"]);
        let mut observer = Delivery::new(1, &full.troubles);
        let first = observer.event(&full, now).unwrap();
        assert_eq!(first.phase, Ongoing);
        assert_eq!(first.troubles[0].phase, Ongoing);
        assert_eq!(first, full);
        observer.told(&first, now);
        assert!(observer.event(&full, now).is_none());
    }

    #[test]
    fn only_what_got_through_counts_as_told() {
        let now = Instant::now();
        let calm = disks(1, &[]);
        let mut observer = Delivery::new(1, &[]);
        assert_eq!(observer.event(&calm, now).unwrap().phase, Calm);
        observer.told(&calm, now);
        let full = disks(10, &["/"]);
        let began = observer.event(&full, now).unwrap();
        assert_eq!(began.phase, Began);
        assert_eq!(observer.event(&full, now).unwrap(), began);
        // It ended before the engine came back.
        assert!(observer.event(&calm, now).is_none());

        let later = disks(20, &["/"]);
        let second = observer.event(&later, now).unwrap();
        assert_ne!(second.event_id, began.event_id);
        observer.told(&second, now);
        let ongoing = observer.event(&later, now + EVERY).unwrap();
        assert_eq!(ongoing.phase, Ongoing);
        assert_eq!(ongoing.event_id, second.event_id);
        let end = observer.event(&calm, now).unwrap();
        assert_eq!(end.phase, Over);
        assert_eq!(end.over[0].phase, Over);
        assert_ne!(end.over[0].event_id, second.troubles[0].event_id);
        assert_eq!(observer.event(&calm, now).unwrap(), end);
        observer.told(&end, now);
        assert!(observer.event(&calm, now + EVERY).is_none());
        let repeat = observer.event(&calm, now + OVER_AGAIN).unwrap();
        assert_eq!(repeat, end);
        observer.told(&repeat, now + OVER_AGAIN);
        assert!(observer.next().is_none());
    }

    #[test]
    fn a_beginning_that_may_have_got_through_is_ended_too() {
        let now = Instant::now();
        let (calm, full) = (disks(1, &[]), disks(10, &["/"]));
        let mut observer = Delivery::new(1, &[]);
        observer.told(&calm, now);
        let began = observer.event(&full, now).unwrap();
        // It was heard, its answer was lost, and the shortage is over before
        // the next try.
        observer.sending(&began);
        let end = observer.event(&calm, now).unwrap();
        assert_eq!(end.phase, Over);
        assert_eq!(end.over.len(), 1);
        assert_eq!(end.over[0].since, 10);
        observer.sending(&end);
        assert_eq!(observer.event(&calm, now).unwrap(), end);
        observer.told(&end, now);
        assert!(observer.event(&calm, now).is_none());

        // Tried again while it lasts: still the beginning, with its id.
        let mut observer = Delivery::new(2, &[]);
        observer.told(&calm, now);
        observer.sending(&began);
        assert_eq!(observer.event(&full, now).unwrap(), began);

        // The same for the first event of all.
        let mut observer = Delivery::new(3, &full.troubles);
        let first = observer.event(&full, now).unwrap();
        observer.sending(&first);
        assert_eq!(observer.event(&calm, now).unwrap().phase, Over);
    }

    #[test]
    fn the_items_keep_their_ids_when_the_news_grows_or_changes_order() {
        let now = Instant::now();
        let mut observer = Delivery::new(1, &[]);
        let one = disks(10, &["/"]);
        let both = disks(10, &["/", "/home"]);
        let began = observer.event(&one, now).unwrap();
        let two = observer.event(&both, now).unwrap();
        assert_ne!(two.troubles[0].event_id, two.troubles[1].event_id);
        assert_eq!(two.troubles[0].event_id, began.troubles[0].event_id);
        assert_ne!(two.event_id, began.event_id);
        assert_eq!(two.event_id, disks(10, &["/home", "/"]).event_id);

        observer.told(&began, now);
        let mixed = observer.event(&both, now).unwrap();
        assert_eq!(mixed.phase, Began);
        assert_eq!(mixed.troubles[0].phase, Ongoing);
        assert_eq!(mixed.troubles[1].phase, Began);
        assert_eq!(mixed.event_id, two.event_id);
        observer.told(&mixed, now);
        let ended = observer.event(&one, now).unwrap();
        assert_eq!(ended.phase, Over);
        assert_eq!(ended.troubles, one.troubles);
        assert_eq!(ended.over[0].mount.as_deref(), Some("/home"));
        let end = serde_json::to_value(&ended.over[0]).unwrap();
        assert!(end.get("users").is_none());

        // Before the end got through, a different shortage began.
        let other = disks(20, &["/tmp"]);
        let changed = observer.event(&other, now).unwrap();
        assert_eq!(changed.phase, Began);
        assert_eq!(changed.over.len(), 2);
        assert_eq!(changed.over[1], ended.over[0]);
        observer.told(&changed, now);
        let repeat = observer.event(&other, now + OVER_AGAIN).unwrap();
        assert_eq!(repeat.phase, Over);
        assert_eq!(repeat.troubles[0].phase, Ongoing);
        assert_eq!(repeat.event_id, changed.event_id);
    }
}
