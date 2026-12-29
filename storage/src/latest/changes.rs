//! Tells the observers of `storage::on-latest-changed` that a bucket's
//! newest files changed: at once, then at most once every [`EVERY`] for each
//! bucket, the last change included.

use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// The shortest time between two calls for one bucket.
pub const EVERY: Duration = Duration::from_secs(1);

/// Who is told: the engine in the worker, a recorder in the tests.
#[async_trait]
pub trait Announce: Send + Sync {
    /// Whether anybody listens. Nothing is kept for later when nobody does.
    fn wanted(&self) -> bool;
    async fn announce(&self, bucket: String);
}

struct Beat {
    /// When the last call began.
    last: Instant,
    /// A call is on its way, at once or when [`EVERY`] has passed. It tells
    /// of every change until it begins.
    due: bool,
}

#[derive(Default)]
pub struct Changes {
    out: Option<Arc<dyn Announce>>,
    beats: Arc<Mutex<HashMap<String, Beat>>>,
}

impl Changes {
    pub fn new(out: Arc<dyn Announce>) -> Self {
        Self {
            out: Some(out),
            beats: Arc::default(),
        }
    }

    /// `bucket` changed.
    pub fn touch(&self, bucket: &str) {
        let Some(out) = self.out.as_ref().filter(|out| out.wanted()) else {
            return;
        };
        let now = Instant::now();
        let wait = {
            let mut beats = self.beats.lock().expect("latest beats poisoned");
            match beats.get_mut(bucket) {
                Some(beat) if beat.due => return,
                Some(beat) if now.duration_since(beat.last) < EVERY => {
                    beat.due = true;
                    Some(beat.last + EVERY)
                }
                _ => {
                    beats.retain(|_, beat| beat.due || now.duration_since(beat.last) < EVERY);
                    let beat = Beat {
                        last: now,
                        due: true,
                    };
                    beats.insert(bucket.to_string(), beat);
                    None
                }
            }
        };
        let (out, beats, bucket) = (out.clone(), self.beats.clone(), bucket.to_string());
        tokio::spawn(async move {
            if let Some(wait) = wait {
                tokio::time::sleep_until(wait).await;
            }
            if let Some(beat) = beats
                .lock()
                .expect("latest beats poisoned")
                .get_mut(&bucket)
            {
                beat.last = Instant::now();
                beat.due = false;
            }
            out.announce(bucket).await;
        });
    }
}

#[cfg(test)]
pub mod testing {
    use super::*;

    /// Records the calls, and when each came.
    #[derive(Default)]
    pub struct Heard(pub Mutex<Vec<(String, Instant)>>);

    impl Heard {
        pub fn of(&self, bucket: &str) -> usize {
            let calls = self.0.lock().unwrap();
            calls.iter().filter(|(name, _)| name == bucket).count()
        }
    }

    #[async_trait]
    impl Announce for Heard {
        fn wanted(&self) -> bool {
            true
        }

        async fn announce(&self, bucket: String) {
            self.0.lock().unwrap().push((bucket, Instant::now()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::Heard;
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn a_burst_is_told_at_once_and_then_once_a_second() {
        let heard = Arc::new(Heard::default());
        let changes = Changes::new(heard.clone());
        let start = Instant::now();
        // 2.5 seconds of changes, one every 10 ms, and another bucket.
        for _ in 0..250 {
            changes.touch("photos");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        changes.touch("logs");
        tokio::time::sleep(Duration::from_secs(5)).await;
        let calls = heard.0.lock().unwrap().clone();
        let photos: Vec<u128> = calls
            .iter()
            .filter(|(bucket, _)| bucket == "photos")
            .map(|(_, at)| at.duration_since(start).as_millis())
            .collect();
        assert_eq!(photos.len(), 4, "{photos:?}");
        assert!(photos[0] < 10, "the first change waits for nothing");
        assert!(photos.windows(2).all(|two| two[1] - two[0] >= 1_000));
        assert!(photos[3] >= 2_490, "the last change is told");
        assert_eq!(heard.of("logs"), 1);
    }

    /// The thread stands still between a change and its call, on real time:
    /// a paused clock would let the call go first.
    #[tokio::test]
    async fn a_call_that_starts_late_is_not_followed_by_another_at_once() {
        let heard = Arc::new(Heard::default());
        let changes = Changes::new(heard.clone());
        changes.touch("photos");
        std::thread::sleep(EVERY + Duration::from_millis(50));
        changes.touch("photos");
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(heard.of("photos"), 1, "it tells of both");
        changes.touch("photos");
        tokio::time::sleep(EVERY).await;
        let calls = heard.0.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert!(calls[1].1 - calls[0].1 >= EVERY);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_is_kept_while_nobody_listens() {
        struct Nobody;
        #[async_trait]
        impl Announce for Nobody {
            fn wanted(&self) -> bool {
                false
            }
            async fn announce(&self, _bucket: String) {
                panic!("nobody listens");
            }
        }
        let changes = Changes::new(Arc::new(Nobody));
        changes.touch("photos");
        assert!(changes.beats.lock().unwrap().is_empty());
        tokio::time::sleep(EVERY * 3).await;
    }
}
