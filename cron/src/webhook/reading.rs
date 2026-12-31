//! The requests to one address whose body and signature are being looked at.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;

const AT_ONCE: usize = 8;

/// Who knows an address and not its key can send a body slowly. So nothing
/// else waits for a request until it is read and its signature is right, and
/// with too many at once the oldest gives way to a new one.
#[derive(Default)]
pub struct Reading(Mutex<VecDeque<Arc<Notify>>>);

struct Place<'a>(&'a Reading, Arc<Notify>);

impl Reading {
    fn all(&self) -> MutexGuard<'_, VecDeque<Arc<Notify>>> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// `None` as well when it had to give way.
    pub async fn read<T>(&self, request: impl Future<Output = Option<T>>) -> Option<T> {
        let place = Place(self, Arc::default());
        {
            let mut all = self.all();
            if all.len() >= AT_ONCE
                && let Some(oldest) = all.pop_front()
            {
                oldest.notify_one();
            }
            all.push_back(place.1.clone());
        }
        tokio::select! {
            read = request => read,
            () = place.1.notified() => None,
        }
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.all().retain(|other| !Arc::ptr_eq(other, &self.1));
    }
}
