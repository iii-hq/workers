//! Whose text the windows of a link come from: this worker's, or `web`'s own.
//!
//! An offset counts in the text the first window came from. When a later window can't be read here, `web` may only go
//! on by itself if the first one was its own. Otherwise its window would come from another text, and nobody would be
//! told. A link nobody knows anything about counts as this worker's: then the failure is said.
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

use crate::config::MOST_KEEP_MINUTES;
use crate::shelf::Key;

/// How long somebody may take from one window to the next: longer than any text is kept.
const REMEMBERED: Duration = Duration::from_secs((MOST_KEEP_MINUTES + 60) * 60);

/// The most links to remember. The oldest goes first.
const MOST: usize = 10_000;

#[derive(Default)]
pub struct Windows {
    links: Mutex<HashMap<Key, Link>>,
}

/// When each last answered. Two callers can have the windows of one link from two texts.
#[derive(Default)]
struct Link {
    here: Option<Instant>,
    web: Option<Instant>,
}

impl Windows {
    /// A window was answered from the text kept here.
    pub fn answered_here(&self, key: Key) {
        self.note(key, |link| link.here = Some(Instant::now()));
    }

    /// The first window was left to `web`.
    pub fn left_to_web(&self, key: Key) {
        self.note(key, |link| link.web = Some(Instant::now()));
    }

    /// Whether every caller who reads on in this link has `web`'s text.
    pub fn are_webs(&self, key: &Key) -> bool {
        let links = self.links.lock().unwrap_or_else(PoisonError::into_inner);
        links
            .get(key)
            .is_some_and(|link| !is_recent(link.here) && is_recent(link.web))
    }

    fn note(&self, key: Key, change: impl FnOnce(&mut Link)) {
        let mut links = self.links.lock().unwrap_or_else(PoisonError::into_inner);
        if links.len() >= MOST && !links.contains_key(&key) {
            links.retain(|_, link| is_recent(link.last()));
        }
        if links.len() >= MOST && !links.contains_key(&key) {
            let oldest = links.iter().min_by_key(|(_, link)| link.last());
            if let Some(key) = oldest.map(|(key, _)| *key) {
                links.remove(&key);
            }
        }
        change(links.entry(key).or_default());
    }
}

impl Link {
    fn last(&self) -> Option<Instant> {
        self.here.max(self.web)
    }
}

fn is_recent(at: Option<Instant>) -> bool {
    at.is_some_and(|at| at.elapsed() < REMEMBERED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(number: usize) -> Key {
        let mut key = Key::default();
        key[..8].copy_from_slice(&number.to_le_bytes());
        key
    }

    #[tokio::test(start_paused = true)]
    async fn r7_only_a_link_known_to_be_webs_is_webs() {
        let windows = Windows::default();
        assert!(!windows.are_webs(&key(1)), "unknown");
        windows.left_to_web(key(1));
        assert!(windows.are_webs(&key(1)));
        assert!(!windows.are_webs(&key(2)));
        windows.answered_here(key(1));
        windows.left_to_web(key(1));
        assert!(
            !windows.are_webs(&key(1)),
            "somebody has the text from here"
        );
        tokio::time::sleep(REMEMBERED).await;
        assert!(!windows.are_webs(&key(1)), "too long ago");
        windows.left_to_web(key(1));
        assert!(windows.are_webs(&key(1)));
    }

    #[tokio::test(start_paused = true)]
    async fn r7_a_great_many_links_push_out_the_oldest() {
        let windows = Windows::default();
        for number in 0..=MOST {
            windows.left_to_web(key(number));
            tokio::time::advance(Duration::from_millis(1)).await;
        }
        assert_eq!(windows.links.lock().unwrap().len(), MOST);
        assert!(!windows.are_webs(&key(0)));
        assert!(windows.are_webs(&key(1)) && windows.are_webs(&key(MOST)));
    }
}
