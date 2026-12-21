//! Configuration changes need a consistent map, but independent sign-ins
//! should not wait for another server's discovery or token exchange.
use super::Policy;
use crate::server::Manager;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedMutexGuard};

#[derive(Default)]
pub(crate) struct Control {
    pub policy: Policy,
    pub(super) writer: AsyncMutex<()>,
    sessions: Mutex<BTreeMap<String, Weak<AsyncMutex<()>>>>,
    pub callback: OnceLock<String>,
    retry: OnceLock<Retry>,
}

pub type SessionGuard = OwnedMutexGuard<()>;

impl Control {
    pub(crate) fn new(policy: Policy) -> Self {
        Self {
            policy,
            ..Self::default()
        }
    }

    pub(crate) async fn session(&self, name: &str) -> SessionGuard {
        let lock = {
            let mut sessions = self.sessions.lock().unwrap();
            sessions.retain(|_, weak| weak.strong_count() > 0);
            let slot = sessions.entry(name.to_owned()).or_default();
            slot.upgrade().unwrap_or_else(|| {
                let lock = Arc::new(AsyncMutex::new(()));
                *slot = Arc::downgrade(&lock);
                lock
            })
        };
        lock.lock_owned().await
    }

    pub(crate) async fn selected(&self, name: &str) -> Option<SessionGuard> {
        if self.policy.enabled() {
            Some(self.session(name).await)
        } else {
            None
        }
    }

    pub(crate) fn stop(&self) {
        if let Some(retry) = self.retry.get() {
            retry.task.abort();
        }
    }
}

struct Retry {
    wake: Arc<Notify>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Retry {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Retry {
    fn start(manager: Weak<Manager>) -> Self {
        let wake = Arc::new(Notify::new());
        let signal = wake.clone();
        let task = tokio::spawn(async move {
            loop {
                signal.notified().await;
                let mut delay = 1;
                loop {
                    tokio::time::sleep(Duration::from_secs(delay)).await;
                    let Some(m) = manager.upgrade() else { return };
                    if m.reload().await.is_ok() {
                        break;
                    }
                    delay = (delay * 2).min(30);
                }
            }
        });
        Self { wake, task }
    }
}

impl Manager {
    /// A vault starting after configuration won't produce a change event.
    /// Coalesce failures into one retry task without delaying the observer.
    pub async fn reload_after_change(self: &Arc<Self>) -> Result<(), String> {
        let result = self.reload().await;
        if self.control.policy.enabled() && result.is_err() {
            self.control
                .retry
                .get_or_init(|| Retry::start(Arc::downgrade(self)))
                .wake
                .notify_one();
        }
        result
    }
}
