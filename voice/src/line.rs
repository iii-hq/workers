//! Chunks of sound in the order they were recorded.
//!
//! The functions of a worker run side by side, and a network may turn two
//! messages around, so a chunk can overtake the one before it. Each waits
//! here until its turn comes: `seq` rises by one a chunk.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::time::Instant;

/// How long a chunk waits for the ones missing before it. A caller that skips
/// a number is late by this much, once.
const HOLD: Duration = Duration::from_millis(250);
/// Chunks that wait at a time, about 6 s of sound: a connection that comes back
/// sends all it held at once. With one more the oldest goes on.
const MOST: usize = 64;
/// Chunks sent just before a stop may start after it.
const GRACE: Duration = Duration::from_millis(30);

#[derive(Default)]
pub struct Line {
    state: Mutex<State>,
    /// Nobody waits and nobody has its turn.
    idle: Notify,
}

#[derive(Default)]
struct State {
    /// The last chunk that had its turn.
    last: Option<u64>,
    /// How to wake each of those that wait.
    waiting: BTreeMap<u64, Arc<Notify>>,
    /// One has its turn now.
    busy: bool,
    #[cfg(test)]
    tries: usize,
}

impl State {
    fn refuse(&self, seq: u64) -> Result<(), String> {
        match self.last {
            Some(last) if seq <= last => Err(format!(
                "chunk seq {seq} is not after the last accepted seq {last}"
            )),
            _ if self.waiting.contains_key(&seq) => Err(format!("chunk seq {seq} came twice")),
            _ => Ok(()),
        }
    }

    /// Wake the first of those that wait: nobody else can go.
    fn wake(&self) {
        if let Some(first) = self.waiting.values().next() {
            first.notify_one();
        }
    }

    /// Whether `seq` goes now. A `late` one waits for nobody missing.
    fn enter(&mut self, seq: u64, late: bool) -> bool {
        #[cfg(test)]
        {
            self.tries += 1;
        }
        if self.busy || self.waiting.keys().next() != Some(&seq) {
            return false;
        }
        let next = match self.last {
            Some(last) => seq == last + 1,
            None => seq <= 1,
        };
        if !next && !late && self.waiting.len() <= MOST {
            return false;
        }
        self.waiting.remove(&seq);
        self.last = Some(seq);
        self.busy = true;
        true
    }
}

/// The turn of a chunk: the next one goes when it is dropped.
pub struct Turn<'a> {
    line: &'a Line,
    seq: u64,
    has_it: bool,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut state = self.line.lock();
        if self.has_it {
            state.busy = false;
        } else {
            state.waiting.remove(&self.seq);
        }
        state.wake();
        if state.waiting.is_empty() && !state.busy {
            self.line.idle.notify_waiters();
        }
    }
}

impl Line {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().expect("no panics under this lock")
    }

    /// Wait for the turn of chunk `seq`. Refused when a later one had it.
    pub async fn turn(&self, seq: u64) -> Result<Turn<'_>, String> {
        let called = Arc::new(Notify::new());
        {
            let mut state = self.lock();
            state.refuse(seq)?;
            state.waiting.insert(seq, called.clone());
            // It may be the one too many that lets the first go.
            state.wake();
        }
        let mut turn = Turn {
            line: self,
            seq,
            has_it: false,
        };
        let until = Instant::now() + HOLD;
        loop {
            let late = Instant::now() >= until;
            if self.lock().enter(seq, late) {
                turn.has_it = true;
                return Ok(turn);
            }
            tokio::select! {
                () = called.notified() => {}
                () = tokio::time::sleep_until(until), if !late => {}
            }
        }
    }

    /// Wait until no chunk is on its way in, those sent just now too.
    pub async fn quiet(&self) {
        tokio::time::sleep(GRACE).await;
        let until = Instant::now() + 2 * HOLD;
        loop {
            let idle = self.idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            {
                let state = self.lock();
                if state.waiting.is_empty() && !state.busy {
                    return;
                }
            }
            if tokio::time::timeout_at(until, idle).await.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The chunks arrive in this order, all at once; the order they went in,
    /// and those refused.
    async fn arrive(line: &Arc<Line>, order: &[u64]) -> (Vec<u64>, Vec<u64>) {
        let went = Arc::new(Mutex::new((Vec::new(), Vec::new())));
        let mut chunks = tokio::task::JoinSet::new();
        for &seq in order {
            let (line, went) = (line.clone(), went.clone());
            chunks.spawn(async move {
                match line.turn(seq).await {
                    Ok(_turn) => {
                        // Somebody else runs meanwhile.
                        tokio::task::yield_now().await;
                        went.lock().unwrap().0.push(seq);
                    }
                    Err(_) => went.lock().unwrap().1.push(seq),
                }
            });
            tokio::task::yield_now().await;
        }
        while chunks.join_next().await.is_some() {}
        let went = went.lock().unwrap();
        went.clone()
    }

    #[tokio::test(start_paused = true)]
    async fn chunks_that_overtake_each_other_go_in_order() {
        let line = Arc::new(Line::default());
        let started = Instant::now();
        assert_eq!(arrive(&line, &[2, 1, 3]).await.0, [1, 2, 3]);
        let shuffled = [9, 5, 4, 7, 6, 8, 12, 10, 11];
        assert_eq!(
            arrive(&line, &shuffled).await.0,
            [4, 5, 6, 7, 8, 9, 10, 11, 12]
        );
        assert_eq!(started.elapsed(), Duration::ZERO, "nobody had to wait");
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_never_comes_is_waited_for_a_moment() {
        let line = Arc::new(Line::default());
        arrive(&line, &[1]).await;
        let started = Instant::now();
        assert_eq!(arrive(&line, &[4, 3, 5]).await.0, [3, 4, 5]);
        assert_eq!(started.elapsed(), HOLD);
        // Too late, or twice.
        let (went, refused) = arrive(&line, &[2, 5, 6]).await;
        assert_eq!((went, refused), (vec![6], vec![2, 5]));
        assert_eq!(started.elapsed(), HOLD);
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_goes_on_with_any_higher_number() {
        let line = Arc::new(Line::default());
        assert_eq!(arrive(&line, &[900, 901]).await.0, [900, 901]);
    }

    #[tokio::test(start_paused = true)]
    async fn no_more_than_a_few_wait() {
        let line = Arc::new(Line::default());
        let started = Instant::now();
        let order: Vec<u64> = (10..=10 + MOST as u64).collect();
        assert_eq!(arrive(&line, &order).await.0, order);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn a_flood_wakes_only_whoever_is_next() {
        let line = Arc::new(Line::default());
        // Backwards in blocks, so that nearly all of them wait.
        let order: Vec<u64> = (0..32)
            .flat_map(|block| (1..=60).rev().map(move |seq| block * 60 + seq))
            .collect();
        let (went, refused) = arrive(&line, &order).await;
        assert!(went.is_sorted() && refused.is_empty());
        let tries = line.lock().tries;
        assert!(tries <= 4 * order.len(), "{tries} for {}", order.len());
    }

    #[tokio::test(start_paused = true)]
    async fn one_that_gives_up_holds_nobody() {
        let line = Arc::new(Line::default());
        arrive(&line, &[1]).await;
        let waits = line.clone();
        let third = tokio::spawn(async move { waits.turn(3).await.map(drop) });
        tokio::task::yield_now().await;
        third.abort();
        let _ = third.await;
        assert_eq!(arrive(&line, &[2, 4]).await.0, [2, 4]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stop_waits_for_the_chunks_before_it() {
        let line = Arc::new(Line::default());
        arrive(&line, &[1]).await;
        let went = Arc::new(Mutex::new(false));
        let (waits, told) = (line.clone(), went.clone());
        let third = tokio::spawn(async move {
            let _turn = waits.turn(3).await.unwrap();
            *told.lock().unwrap() = true;
        });
        line.quiet().await;
        assert!(*went.lock().unwrap());
        third.await.unwrap();
    }
}
