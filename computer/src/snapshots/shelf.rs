//! The SnapShots no console took yet, in memory only.
//!
//! Every open console page hears of a new one and asks for it; exactly one
//! gets it: the page the person used last. If that one never says that it is
//! done, the SnapShot waits again.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::clock::now_ms;

/// Forgotten after this long.
const KEEP: Duration = Duration::from_secs(60 * 60);
/// Most that wait; the oldest leave first.
const MAX_WAITING: usize = 10;
/// How long the pages have to ask before one is chosen.
const CHOOSING: Duration = Duration::from_millis(400);
/// How long the chosen page has between two reads, and to say it is done.
const CLAIMED: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
}

#[derive(Debug)]
pub struct SnapShot {
    pub app: String,
    pub title: String,
    pub picture: Picture,
    /// What the window says, without its password fields.
    pub text: Option<String>,
}

struct Kept {
    id: String,
    shot: Arc<SnapShot>,
    taken: Instant,
    /// Of each page that asks: how long ago it was used when one is chosen, and
    /// its number.
    offers: Vec<(u64, u64)>,
    choose_at: Instant,
    /// The offer of the page that has it, and until when.
    claimed: Option<(u64, Instant)>,
}

impl Kept {
    /// The number of the page that has it.
    fn holder(&self, now: Instant) -> Option<u64> {
        self.claimed
            .filter(|(_, until)| now < *until)
            .map(|(number, _)| number)
    }
}

#[derive(Default)]
struct Inner {
    kept: Vec<Kept>,
    /// Counts SnapShots and offers.
    number: u64,
}

#[derive(Default)]
pub struct Shelf {
    inner: Mutex<Inner>,
}

impl Shelf {
    /// Without those that are too old.
    fn lock(&self, now: Instant) -> MutexGuard<'_, Inner> {
        let mut inner = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner.kept.retain(|k| now < k.taken + KEEP);
        inner
    }

    /// Its id.
    pub fn add(&self, shot: SnapShot) -> String {
        let now = Instant::now();
        let mut inner = self.lock(now);
        inner.number += 1;
        let id = format!("{:x}-{}", now_ms(), inner.number);
        inner.kept.push(Kept {
            id: id.clone(),
            shot: Arc::new(shot),
            taken: now,
            offers: Vec::new(),
            choose_at: now,
            claimed: None,
        });
        let over = inner.kept.len().saturating_sub(MAX_WAITING);
        inner.kept.drain(..over);
        id
    }

    /// Forget the old ones: called now and then, so that a picture doesn't
    /// stay until somebody asks.
    pub fn tidy(&self) {
        drop(self.lock(Instant::now()));
    }

    pub fn clear(&self) {
        self.lock(Instant::now()).kept.clear();
    }

    /// The ids of those no page has, the oldest first.
    pub fn waiting(&self) -> Vec<String> {
        let now = Instant::now();
        self.lock(now)
            .kept
            .iter()
            .filter(|k| k.holder(now).is_none())
            .map(|k| k.id.clone())
            .collect()
    }

    /// Ask for one, as a page the person last used `used_ms_ago`. Answers once
    /// the others had time to ask; `None` when another page gets it, or when
    /// it is gone. The number is what the page reads it with.
    pub async fn claim(&self, id: &str, used_ms_ago: u64) -> Option<(u64, Arc<SnapShot>)> {
        let (offer, choose_at) = {
            let now = Instant::now();
            let mut inner = self.lock(now);
            inner.number += 1;
            let number = inner.number;
            let kept = inner.kept.iter_mut().find(|k| k.id == id)?;
            if kept.holder(now).is_some() {
                return None;
            }
            if kept.offers.is_empty() {
                kept.choose_at = now + CHOOSING;
            }
            // They ask one after the other: counted to the same moment.
            let until_then = kept.choose_at.saturating_duration_since(now).as_millis() as u64;
            let offer = (used_ms_ago.saturating_add(until_then), number);
            kept.offers.push(offer);
            (offer, kept.choose_at)
        };
        tokio::time::sleep_until(choose_at).await;
        let now = Instant::now();
        let mut inner = self.lock(now);
        let kept = inner.kept.iter_mut().find(|k| k.id == id)?;
        if kept.holder(now).is_some() || kept.offers.iter().min() != Some(&offer) {
            return None;
        }
        kept.offers.clear();
        kept.claimed = Some((offer.1, now + CLAIMED));
        Some((offer.1, kept.shot.clone()))
    }

    /// For the page that has it by this `claim`: `None` when it is no longer its
    /// own. Reading keeps it.
    pub fn read(&self, id: &str, claim: u64) -> Option<Arc<SnapShot>> {
        let now = Instant::now();
        let mut inner = self.lock(now);
        let kept = inner.kept.iter_mut().find(|k| k.id == id)?;
        if kept.holder(now) != Some(claim) {
            return None;
        }
        kept.claimed = Some((claim, now + CLAIMED));
        Some(kept.shot.clone())
    }

    /// It is in a draft: forget it. False when it was gone already.
    pub fn done(&self, id: &str) -> bool {
        let mut inner = self.lock(Instant::now());
        let before = inner.kept.len();
        inner.kept.retain(|k| k.id != id);
        inner.kept.len() < before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(app: &str) -> SnapShot {
        SnapShot {
            app: app.to_string(),
            title: "report.md".to_string(),
            picture: Picture {
                bytes: vec![1, 2, 3],
                mime: "image/png",
            },
            text: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn the_page_used_last_gets_it_and_no_other() {
        let shelf = Shelf::default();
        let id = shelf.add(shot("Notes"));
        let (old, last, never) = tokio::join!(
            shelf.claim(&id, 90_000),
            shelf.claim(&id, 2_000),
            shelf.claim(&id, u64::MAX),
        );
        assert!(old.is_none() && never.is_none());
        let (claim, last) = last.unwrap();
        assert_eq!(last.app, "Notes");
        assert!(shelf.claim(&id, 0).await.is_none(), "it is taken");
        assert!(shelf.waiting().is_empty());
        assert!(shelf.read(&id, claim).is_some());
        assert!(shelf.read(&id, claim + 1).is_none());
        assert!(shelf.done(&id));
        assert!(!shelf.done(&id));
        assert!(shelf.read(&id, claim).is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn the_page_used_last_gets_it_also_when_it_asks_later() {
        let shelf = Shelf::default();
        let id = shelf.add(shot("Notes"));
        let later = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            // Used since the other one asked, and 300 ms ago by its own clock.
            shelf.claim(&id, 299).await
        };
        let (first, later) = tokio::join!(shelf.claim(&id, 20), later);
        assert!(first.is_none() && later.is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn pages_used_equally_long_ago_do_not_both_get_it() {
        let shelf = Shelf::default();
        let id = shelf.add(shot("Notes"));
        let (a, b) = tokio::join!(shelf.claim(&id, 5), shelf.claim(&id, 5));
        assert!(a.is_some() && b.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_vanished_gives_it_back() {
        let shelf = Shelf::default();
        let id = shelf.add(shot("Notes"));
        assert!(shelf.read(&id, 0).is_none(), "nobody has it yet");
        let (claim, _) = shelf.claim(&id, 0).await.unwrap();
        tokio::time::advance(CLAIMED - Duration::from_secs(1)).await;
        assert!(shelf.read(&id, claim).is_some(), "still reading");
        tokio::time::advance(CLAIMED - Duration::from_secs(1)).await;
        assert!(shelf.waiting().is_empty());
        tokio::time::advance(Duration::from_secs(2)).await;
        assert!(shelf.read(&id, claim).is_none());
        assert_eq!(shelf.waiting(), vec![id.clone()]);
        // The first page goes on while another one has it.
        let (other, _) = shelf.claim(&id, 0).await.unwrap();
        assert!(shelf.read(&id, claim).is_none());
        assert!(shelf.read(&id, other).is_some());
    }

    #[tokio::test(start_paused = true)]
    async fn it_is_forgotten_after_an_hour() {
        let shelf = Shelf::default();
        let id = shelf.add(shot("Notes"));
        tokio::time::advance(KEEP - Duration::from_secs(1)).await;
        assert_eq!(shelf.waiting(), vec![id.clone()]);
        tokio::time::advance(Duration::from_secs(1)).await;
        shelf.tidy();
        assert!(shelf.inner.lock().unwrap().kept.is_empty());
        assert!(shelf.claim(&id, 0).await.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn only_so_many_wait_and_off_forgets_them() {
        let shelf = Shelf::default();
        let ids: Vec<String> = (0..MAX_WAITING + 2)
            .map(|_| shelf.add(shot("Notes")))
            .collect();
        assert_eq!(shelf.waiting(), ids[2..]);
        shelf.clear();
        assert!(shelf.waiting().is_empty());
    }
}
