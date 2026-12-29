//! The clock of the items that somebody has open. Each `id` that an observer of
//! `github::items::on-change` names is read again when the answer that
//! `github::items::read` gave is due: once however many observe it, and through
//! the same kept answer, so a page's read and this one are one request. What it
//! brings is compared and told in [`super::given`].

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use iii_sdk::IIIClient;
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinHandle;

use super::address::address;
use super::given;
use super::on_change::{ON_CHANGE_FN, OnChangeArgs};
use super::read;
use crate::config::Config;
use crate::configuration::ConfigCell;
use crate::reads::budget;

/// The longest that one waits before it is looked up when it is due: a read by
/// a page can have moved that, and none is due again sooner than this.
const LOOKS_UP: Duration = Duration::from_secs(60);

/// Items that are looked at at all, of all observers together.
pub(super) const MOST_OPEN: usize = 200;
/// Items of one host that are read at once: GitHub refuses more than some.
pub(super) const AT_ONCE: usize = 4;

/// Reads the item when it is due, and says how long until it is again. `open`:
/// how many are open in all.
pub(super) async fn look(cfg: &Config, id: &str, open: usize) -> Duration {
    if let Some(left) = given::left(id, open) {
        return left;
    }
    if let Err(e) = budget::by_itself(read::look(cfg, id)).await {
        tracing::debug!(error = %e, "a look at an open item failed");
    }
    given::left(id, open).unwrap_or(given::AGAIN)
}

/// The ids that these observers name, each once.
pub(super) fn observed(args: impl Iterator<Item = OnChangeArgs>) -> BTreeSet<String> {
    let ids = args.flat_map(|args| args.ids.unwrap_or_default());
    let ids: BTreeSet<String> = ids.map(|id| id.to_ascii_lowercase()).collect();
    // Once, and not each time that they are looked up.
    static SAID: AtomicBool = AtomicBool::new(false);
    let too_many = ids.len() > MOST_OPEN;
    if too_many && !SAID.load(Ordering::Relaxed) {
        let open = ids.len();
        tracing::warn!("{open} items are open, and {MOST_OPEN} are looked at");
    }
    SAID.store(too_many, Ordering::Relaxed);
    ids.into_iter().take(MOST_OPEN).collect()
}

/// A clock for each item that is open, so that a host that is silent keeps back
/// no news of another.
pub(super) struct Clocks {
    cell: ConfigCell,
    /// How many are open, which each of them goes by.
    open: Arc<AtomicUsize>,
    running: HashMap<String, JoinHandle<()>>,
    /// By host.
    doors: HashMap<String, Arc<Semaphore>>,
}

impl Clocks {
    pub fn new(cell: ConfigCell) -> Self {
        Self {
            cell,
            open: Arc::default(),
            running: HashMap::new(),
            doors: HashMap::new(),
        }
    }

    /// From now on these are open, and nothing else is.
    pub fn follow(&mut self, ids: BTreeSet<String>) {
        given::follow(&ids);
        self.open.store(ids.len(), Ordering::Relaxed);
        self.running.retain(|id, clock| {
            let stays = ids.contains(id) && !clock.is_finished();
            if !stays {
                clock.abort();
            }
            stays
        });
        for id in ids {
            if !self.running.contains_key(&id) {
                let host = address(&id).map_or("", |(host, ..)| host).to_string();
                let door = self.doors.entry(host);
                let door = door.or_insert_with(|| Arc::new(Semaphore::new(AT_ONCE)));
                let clock = run(
                    self.cell.clone(),
                    id.clone(),
                    self.open.clone(),
                    door.clone(),
                );
                self.running.insert(id, tokio::spawn(clock));
            }
        }
        // A clock has its door as long as it runs.
        self.doors.retain(|_, door| Arc::strong_count(door) > 1);
    }

    #[cfg(test)]
    pub fn hosts(&self) -> usize {
        self.doors.len()
    }
}

async fn run(cell: ConfigCell, id: String, open: Arc<AtomicUsize>, door: Arc<Semaphore>) {
    loop {
        let cfg = cell.read().await.clone();
        let open = || open.load(Ordering::Relaxed);
        let wait = match given::left(&id, open()) {
            Some(left) => left,
            None => {
                let _turn = door.acquire().await;
                look(&cfg, &id, open()).await
            }
        };
        tokio::time::sleep(wait.min(LOOKS_UP)).await;
    }
}

/// Looks at whatever is open, for as long as it is. `moved`: an observer came or
/// went.
pub(super) async fn keep(iii: Arc<IIIClient>, cell: ConfigCell, moved: Arc<Notify>) {
    let mut clocks = Clocks::new(cell);
    loop {
        let observers = iii.observers(ON_CHANGE_FN);
        clocks.follow(observed(observers.iter().filter_map(|obs| obs.args().ok())));
        tokio::select! {
            () = moved.notified() => {}
            // An observer whose connection broke went without a word.
            () = tokio::time::sleep(LOOKS_UP) => {}
        }
    }
}
