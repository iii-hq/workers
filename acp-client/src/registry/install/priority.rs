//! Manual installs share the lock. A daily check takes it only when free
//! and gives it back after finishing any swap and clearing unused files.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{OwnedRwLockReadGuard, RwLock, RwLockWriteGuard, watch};
use tokio::time::timeout;

use super::lock;

#[derive(Default)]
pub(super) struct Priority {
    manual: Arc<RwLock<()>>,
    check: Mutex<Option<watch::Sender<bool>>>,
}

impl Priority {
    pub(super) fn begin(&self) -> Option<(RwLockWriteGuard<'_, ()>, watch::Sender<bool>)> {
        // Publish the stop signal under the same lock as claiming the check.
        let mut check = lock(&self.check);
        let alone = self.manual.try_write().ok()?;
        let stop = watch::Sender::new(false);
        *check = Some(stop.clone());
        Some((alone, stop))
    }

    pub(super) async fn by_hand(&self) -> Result<OwnedRwLockReadGuard<()>, String> {
        if let Ok(guard) = self.manual.clone().try_read_owned() {
            return Ok(guard);
        }
        if let Some(stop) = lock(&self.check).as_ref() {
            stop.send_replace(true);
        }
        timeout(Duration::from_secs(5), self.manual.clone().read_owned())
            .await
            .map_err(|_| "An update is still finishing. Try again in a moment.".to_string())
    }
}

/// Only for work safe to drop, never for moving files or saving a record.
pub(super) async fn interruptible<T>(
    stop: &watch::Sender<bool>,
    work: impl Future<Output = T>,
) -> Option<T> {
    let mut stopped = stop.subscribe();
    tokio::select! {
        biased;
        _ = stopped.wait_for(|stopped| *stopped) => None,
        done = work => Some(done),
    }
}
