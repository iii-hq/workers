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

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iii_sdk::IIIClient;
use iii_sdk::runtime::IIIConnectionState;
use tokio::sync::Notify;

use crate::model::{Trouble, TroubleEvent, TroubleKind, User};
use crate::platform::ProcScanner;
use crate::procs::Table;
use crate::roster::Roster;
use crate::sampler::now_ms;
use crate::streams::{FIRST_DELTA, publish};
use crate::trouble::{Figures, Judge};
use crate::users::{heaviest, users};

pub const TROUBLE_FN: &str = "system::trouble";
pub const ON_TROUBLE_FN: &str = "system::on-trouble";

/// How long the list of the heaviest is kept while a trouble lasts, and how
/// often its figures are told.
const EVERY: Duration = Duration::from_secs(30);
/// How long the engine may take to name its workers.
const ROSTER_WAIT: Duration = Duration::from_secs(5);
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
    ids: HashSet<String>,
    /// Accepted observers still waiting for their first event.
    pending: Vec<String>,
}

/// The troubles, their observers and the scanner that names the heaviest.
pub struct Watch {
    judge: Mutex<Judge>,
    observers: Mutex<Observers>,
    wake: Notify,
    /// A trouble began or ended and the observers do not know yet.
    changed: AtomicBool,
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
            changed: AtomicBool::new(false),
            users: Mutex::default(),
            scan: tokio::sync::Mutex::new(Scan {
                procs: Some(procs),
                roster,
            }),
            scanning: Arc::default(),
        })
    }

    /// Judges a sample; the sampler calls it with each one.
    pub fn judge(&self, figures: &Figures) {
        if lock(&self.judge).judge(figures) {
            self.changed.store(true, Ordering::SeqCst);
            self.wake.notify_one();
        }
    }

    pub fn observer_added(&self, id: &str) {
        lock(&self.observers).ids.insert(id.to_string());
    }

    pub fn observer_accepted(&self, id: &str) {
        let mut observers = lock(&self.observers);
        if observers.ids.contains(id) {
            observers.pending.push(id.to_string());
            drop(observers);
            self.wake.notify_one();
        }
    }

    pub fn observer_removed(&self, id: &str) {
        let mut observers = lock(&self.observers);
        observers.ids.remove(id);
        observers.pending.retain(|p| p != id);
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
        TroubleEvent {
            at: now_ms(),
            troubles,
        }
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

    /// Tells every observer, or (`only`) some. What does not get through is
    /// told again.
    async fn tell(&self, iii: &IIIClient, event: &TroubleEvent, only: Option<&[String]>) {
        let Ok(event) = serde_json::to_value(event) else {
            return;
        };
        let told = match only {
            None => publish(iii, ON_TROUBLE_FN, event, None).await,
            Some(ids) => {
                let mut told = true;
                for id in ids {
                    told &= publish(iii, ON_TROUBLE_FN, event.clone(), Some(id)).await;
                }
                told
            }
        };
        if !told {
            self.again().await;
        }
    }

    async fn again(&self) {
        self.changed.store(true, Ordering::SeqCst);
        tokio::time::sleep(RETRY).await;
        self.wake.notify_one();
    }

    /// The loop. Runs until the task is aborted.
    pub async fn run(self: Arc<Self>, iii: IIIClient) {
        // When to tell again without a change.
        let mut next: Option<Instant> = None;
        loop {
            let due = tokio::select! {
                () = until(next) => true,
                () = self.wake.notified() => false,
            };
            if lock(&self.observers).ids.is_empty() {
                // Whoever comes gets the verdict of that moment.
                self.changed.store(false, Ordering::SeqCst);
                next = None;
                continue;
            }
            if iii.get_connection_state() != IIIConnectionState::Connected {
                self.again().await;
                continue;
            }
            let changed = self.changed.swap(false, Ordering::SeqCst);
            let all = changed || due;
            let pending = std::mem::take(&mut lock(&self.observers).pending);
            if !all && pending.is_empty() {
                continue;
            }
            let recent = self.recent();
            let explain = recent.is_none() && self.explains();
            // Figures that are merely due can wait for the scan.
            if changed || !explain || !pending.is_empty() {
                let event = self.verdict(&recent.unwrap_or_default());
                let only = (!all).then_some(pending.as_slice());
                self.tell(&iii, &event, only).await;
            }
            if explain {
                let event = self.now(&iii).await;
                self.tell(&iii, &event, None).await;
            }
            if !lock(&self.judge).troubles().is_empty() {
                next = Some(Instant::now() + EVERY);
            } else if changed {
                next = Some(Instant::now() + OVER_AGAIN);
            } else if due {
                next = None;
            }
        }
    }
}
