//! The host→VM entries that wait for the VM's next turn (the app's `HostQueue.swift`): posted from any thread,
//! drained by the VM thread, which sleeps in [`HostQueue::drain`] until an entry, a [`HostQueue::wake`], a timer's
//! due time or [`HostQueue::close`].
//!
//! - An entry with a coalesce key replaces the text of a queued one with the same key, in its place: of a field's
//!   edits in one turn only the last arrives, and never after an event that was posted after an earlier edit. A
//!   replacement that isn't droppable makes the entry so.
//! - Past `capacity`, the oldest droppable entry goes; with none queued, a droppable newcomer goes; a newcomer that
//!   isn't droppable stays even past `capacity` (a response or a mount is never lost; the watchdog bounds how long
//!   a VM can keep from draining). Drops are counted for [`HostQueue::drop_report`].
//! - [`HostQueue::bytes`] counts what the queued entries hold, for the VM's cap on a backlog that keeps growing.
//! - A post never scans the queue: the entries are indexed by their id (their order), the droppable ones apart, so
//!   a long backlog costs each post O(log n).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::limits::MAX_PENDING_HOST_ENTRIES;

/// One queued entry: its json-v0 text, and how it coalesces and drops.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub text: String,
    pub key: Option<String>,
    pub droppable: bool,
    id: u64,
}

/// What one queued entry counts for [`HostQueue::bytes`]: its text, its key twice (the entry's and the key
/// index's), and its share of the queue's own structures.
fn size(text: &str, key: Option<&str>) -> usize {
    const OVERHEAD: usize = 64;
    text.len() + 2 * key.map_or(0, str::len) + OVERHEAD
}

#[derive(Default)]
struct State {
    /// The queued entries by id, which is their order.
    entries: BTreeMap<u64, Entry>,
    /// The ids of the droppable ones among them.
    droppable: BTreeSet<u64>,
    /// The id of the queued entry holding each key.
    by_key: HashMap<String, u64>,
    next_id: u64,
    /// What the queued entries count ([`size`]).
    bytes: usize,
    closed: bool,
    woken: bool,
    dropped: usize,
    last_report: Option<Instant>,
}

pub struct HostQueue {
    capacity: usize,
    state: Mutex<State>,
    changed: Condvar,
}

impl Default for HostQueue {
    fn default() -> Self {
        Self::new(MAX_PENDING_HOST_ENTRIES)
    }
}

impl HostQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What the queued entries hold, in bytes (their texts and keys, the key index's copies, and a fixed share each
    /// for the queue).
    pub fn bytes(&self) -> usize {
        self.lock().bytes
    }

    /// Queues an entry; false when the queue is closed (the entry is dropped).
    pub fn post(&self, text: String, key: Option<String>, droppable: bool) -> bool {
        let mut s = self.lock();
        if s.closed {
            return false;
        }
        if let Some(k) = &key
            && let Some(&id) = s.by_key.get(k)
            && let Some(queued) = s.entries.get_mut(&id)
        {
            let old = queued.text.len();
            let new = text.len();
            queued.text = text;
            let kept = !droppable && queued.droppable;
            if kept {
                queued.droppable = false;
            }
            s.bytes = s.bytes - old + new;
            if kept {
                s.droppable.remove(&id);
            }
            return true;
        }
        if s.entries.len() >= self.capacity {
            let oldest = s.droppable.pop_first();
            if let Some(id) = oldest
                && let Some(e) = s.entries.remove(&id)
            {
                s.bytes -= size(&e.text, e.key.as_deref());
                if let Some(k) = e.key
                    && s.by_key.get(&k) == Some(&e.id)
                {
                    s.by_key.remove(&k);
                }
            }
            if oldest.is_some() || droppable {
                s.dropped += 1;
            }
            if oldest.is_none() && droppable {
                return true;
            }
        }
        let id = s.next_id;
        s.next_id += 1;
        if let Some(k) = &key {
            s.by_key.insert(k.clone(), id);
        }
        s.bytes += size(&text, key.as_deref());
        if droppable {
            s.droppable.insert(id);
        }
        s.entries.insert(
            id,
            Entry {
                text,
                key,
                droppable,
                id,
            },
        );
        self.changed.notify_one();
        true
    }

    /// Waits up to `wait_ns` (0: not at all; negative: until something happens) for an entry, a `wake` or `close`,
    /// then moves up to `max` entries, oldest first, into `out`. False once the queue is closed.
    pub fn drain(&self, wait_ns: i64, max: usize, out: &mut Vec<Entry>) -> bool {
        let mut s = self.lock();
        if wait_ns < 0 {
            while s.entries.is_empty() && !s.woken && !s.closed {
                s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
            }
        } else if wait_ns > 0 {
            let until = Instant::now() + Duration::from_nanos(wait_ns as u64);
            while s.entries.is_empty() && !s.woken && !s.closed {
                let now = Instant::now();
                if now >= until {
                    break;
                }
                s = self
                    .changed
                    .wait_timeout(s, until - now)
                    .unwrap_or_else(|e| e.into_inner())
                    .0;
            }
        }
        s.woken = false;
        if s.closed {
            return false;
        }
        let n = max.min(s.entries.len());
        for _ in 0..n {
            let Some((id, e)) = s.entries.pop_first() else {
                break;
            };
            if e.droppable {
                s.droppable.remove(&id);
            }
            s.bytes -= size(&e.text, e.key.as_deref());
            if let Some(k) = &e.key
                && s.by_key.get(k) == Some(&e.id)
            {
                s.by_key.remove(k);
            }
            out.push(e);
        }
        true
    }

    /// Ends a `drain` wait without an entry (a gc request).
    pub fn wake(&self) {
        let mut s = self.lock();
        s.woken = true;
        self.changed.notify_one();
    }

    /// Drops every queued entry and refuses new ones; a waiting `drain` returns false.
    pub fn close(&self) {
        let mut s = self.lock();
        s.closed = true;
        s.entries.clear();
        s.droppable.clear();
        s.by_key.clear();
        s.bytes = 0;
        self.changed.notify_all();
    }

    /// The entries dropped since the last report, at most once a minute (the first drop is reported at once): 0
    /// when there is nothing to report yet.
    pub fn drop_report(&self, now: Instant) -> usize {
        let mut s = self.lock();
        if s.dropped == 0 {
            return 0;
        }
        if let Some(last) = s.last_report
            && now.duration_since(last) < Duration::from_secs(60)
        {
            return 0;
        }
        let n = s.dropped;
        s.dropped = 0;
        s.last_report = Some(now);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts(out: &[Entry]) -> Vec<&str> {
        out.iter().map(|e| e.text.as_str()).collect()
    }

    #[test]
    fn coalesces_in_place() {
        let q = HostQueue::new(10);
        q.post("a1".into(), Some("a".into()), false);
        q.post("b".into(), None, false);
        q.post("a2".into(), Some("a".into()), false);
        let mut out = Vec::new();
        assert!(q.drain(0, 10, &mut out));
        assert_eq!(texts(&out), ["a2", "b"]);
        // The key is free again after the drain.
        q.post("a3".into(), Some("a".into()), false);
        q.post("c".into(), None, false);
        q.post("a4".into(), Some("a".into()), false);
        out.clear();
        q.drain(0, 10, &mut out);
        assert_eq!(texts(&out), ["a4", "c"]);
    }

    #[test]
    fn drops_the_oldest_droppable_past_capacity() {
        let q = HostQueue::new(2);
        q.post("t1".into(), None, true);
        q.post("r1".into(), None, false);
        q.post("r2".into(), None, false);
        let mut out = Vec::new();
        q.drain(0, 10, &mut out);
        assert_eq!(texts(&out), ["r1", "r2"]);
        assert_eq!(q.drop_report(Instant::now()), 1);
    }

    #[test]
    fn a_droppable_newcomer_goes_when_none_queued_is_droppable() {
        let q = HostQueue::new(1);
        q.post("r1".into(), None, false);
        assert!(q.post("t1".into(), None, true));
        q.post("r2".into(), None, false);
        let mut out = Vec::new();
        q.drain(0, 10, &mut out);
        assert_eq!(texts(&out), ["r1", "r2"]);
        assert_eq!(q.drop_report(Instant::now()), 1);
        assert_eq!(q.drop_report(Instant::now()), 0);
    }

    #[test]
    fn drains_at_most_max_and_refuses_after_close() {
        let q = HostQueue::new(10);
        for i in 0..5 {
            q.post(format!("e{i}"), None, false);
        }
        let mut out = Vec::new();
        q.drain(0, 2, &mut out);
        assert_eq!(texts(&out), ["e0", "e1"]);
        assert_eq!(q.len(), 3);
        q.close();
        assert!(!q.post("x".into(), None, false));
        assert!(!q.drain(0, 10, &mut out));
        assert!(q.is_empty());
    }

    #[test]
    fn counts_the_bytes_queued() {
        let q = HostQueue::new(2);
        q.post("[1]".into(), Some("k".into()), false);
        assert_eq!(q.bytes(), size("[1]", Some("k")));
        // A coalesced entry counts its new text.
        q.post("[1,2,3]".into(), Some("k".into()), false);
        assert_eq!(q.bytes(), size("[1,2,3]", Some("k")));
        q.post("[2]".into(), None, true);
        // Past capacity the droppable one goes, and its bytes with it.
        q.post("[3]".into(), None, false);
        assert_eq!(q.bytes(), size("[1,2,3]", Some("k")) + size("[3]", None));
        let mut out = Vec::new();
        q.drain(0, 1, &mut out);
        assert_eq!(q.bytes(), size("[3]", None));
        q.close();
        assert_eq!(q.bytes(), 0);
    }

    /// What the queue holds in texts and keys, its key index included.
    fn held(q: &HostQueue) -> usize {
        let s = q.lock();
        s.entries
            .values()
            .map(|e| e.text.len() + e.key.as_ref().map_or(0, String::len))
            .sum::<usize>()
            + s.by_key.keys().map(String::len).sum::<usize>()
    }

    #[test]
    fn the_count_covers_both_copies_of_a_key() {
        let q = HostQueue::new(10);
        let key = "k".repeat(1 << 20);
        for i in 0..4 {
            q.post(format!("[{i}]"), Some(format!("{key}{i}")), false);
        }
        assert!(q.bytes() >= held(&q), "{} < {}", q.bytes(), held(&q));
        let mut out = Vec::new();
        q.drain(0, 2, &mut out);
        assert!(q.bytes() >= held(&q), "{} < {}", q.bytes(), held(&q));
        q.drain(0, 10, &mut out);
        assert_eq!(q.bytes(), 0);
    }

    #[test]
    fn drops_the_droppable_ones_oldest_first() {
        let q = HostQueue::new(3);
        q.post("t1".into(), None, true);
        q.post("r1".into(), None, false);
        q.post("t2".into(), None, true);
        q.post("r2".into(), None, false);
        q.post("r3".into(), None, false);
        q.post("t3".into(), None, true);
        let mut out = Vec::new();
        q.drain(0, 10, &mut out);
        assert_eq!(texts(&out), ["r1", "r2", "r3"]);
        assert_eq!(q.drop_report(Instant::now()), 3);
    }

    #[test]
    fn a_replacement_that_cant_be_dropped_stays() {
        let q = HostQueue::new(2);
        q.post("[\"a\"]".into(), Some("k".into()), true);
        q.post("[\"b\"]".into(), Some("k".into()), false);
        q.post("[1]".into(), None, false);
        // At capacity, with nothing droppable left: a droppable newcomer goes, the key's entry stays.
        q.post("[2]".into(), None, true);
        let mut out = Vec::new();
        q.drain(0, 10, &mut out);
        assert_eq!(texts(&out), ["[\"b\"]", "[1]"]);
        assert!(!out[0].droppable);
        assert_eq!(q.drop_report(Instant::now()), 1);
    }

    #[test]
    fn a_long_backlog_past_capacity_keeps_every_entry_in_order() {
        let q = HostQueue::new(2000);
        for i in 0..6_000 {
            q.post(format!("[{i}]"), None, false);
        }
        // Edits of one field, coalescing into the newest entry.
        for i in 0..6_000 {
            q.post(format!("[\"k\", {i}]"), Some("k".into()), false);
        }
        assert_eq!(q.len(), 6_001);
        assert!(q.lock().droppable.is_empty());
        let mut out = Vec::new();
        q.drain(0, usize::MAX, &mut out);
        assert_eq!(out.len(), 6_001);
        assert!(
            out[..6_000]
                .iter()
                .enumerate()
                .all(|(i, e)| e.text == format!("[{i}]"))
        );
        assert_eq!(out[6_000].text, "[\"k\", 5999]");
    }

    #[test]
    fn wake_ends_a_wait() {
        let q = std::sync::Arc::new(HostQueue::new(10));
        let q2 = q.clone();
        let t = std::thread::spawn(move || {
            let mut out = Vec::new();
            let r = q2.drain(-1, 10, &mut out);
            (r, out.len())
        });
        std::thread::sleep(Duration::from_millis(50));
        q.wake();
        assert_eq!(t.join().unwrap(), (true, 0));
    }

    #[test]
    fn a_timed_wait_returns_empty() {
        let q = HostQueue::new(10);
        let mut out = Vec::new();
        let t0 = Instant::now();
        assert!(q.drain(20_000_000, 10, &mut out));
        assert!(out.is_empty());
        assert!(t0.elapsed() >= Duration::from_millis(15));
    }
}
