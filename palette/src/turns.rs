//! A read that several ask for at once is done once.

use std::future::Future;

use tokio::sync::Mutex;
use tokio::time::Instant;

/// One goes on at a time, and whoever asks meanwhile has its result.
#[derive(Default)]
pub struct Turns {
    /// Held while one goes on: when the last one ended.
    ended: Mutex<Option<Instant>>,
}

impl Turns {
    pub async fn share(&self, work: impl Future<Output = ()>) {
        let asked = Instant::now();
        let mut ended = self.ended.lock().await;
        if ended.is_some_and(|ended| ended > asked) {
            return;
        }
        work.await;
        *ended = Some(Instant::now());
    }
}
