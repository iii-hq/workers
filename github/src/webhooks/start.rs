//! The store as the worker finds it when it starts.

use std::time::Duration;

use super::wiring::{storage_task, validate_config};
use super::*;

/// How long a store that did not open waits for the next try.
const TRY_AGAIN: Duration = Duration::from_secs(30);

/// Opens the store at the start, or says why it does not open. Without webhooks
/// a plain start opens and makes nothing: only what a previous process left
/// behind, a watch or a last notification.
pub(super) async fn store_at_start(config: &WebhookConfig) -> (OnceLock<Store>, Option<String>) {
    let own = config.clone();
    let opened = storage_task(async move {
        let path = &own.storage_path;
        if own.enabled {
            validate_config(&own)?;
            return Store::open(Path::new(path)).map(Some);
        }
        if !left_behind(Path::new(path)).map_err(|e| unopened(path, e))? {
            return Ok(None);
        }
        open(&own).map(Some)
    })
    .await;
    match opened {
        Ok(store) => (store.map(OnceLock::from).unwrap_or_default(), None),
        Err(e) => {
            tracing::error!(error = %e, path = %config.storage_path, "webhook storage unavailable; mutations disabled");
            let again = !config.enabled && !matches!(e, Failure::Settings(_));
            let why = if again {
                tried_again(&e)
            } else {
                e.to_string()
            };
            (OnceLock::new(), Some(why))
        }
    }
}

fn tried_again(e: &Failure) -> String {
    let every = TRY_AGAIN.as_secs();
    format!("{e}. This worker also tries again by itself every {every} seconds")
}

/// Tries to open the store that did not open at the start until it does. The
/// worker then goes on as after a start: a process before it can take longer to
/// end than this one waited.
pub(super) async fn open_when_possible(s: Arc<Service>) {
    loop {
        tokio::time::sleep(TRY_AGAIN).await;
        let service = s.clone();
        let tried = storage_task(async move { service.open_if_there().await }).await;
        // `github::pr::watch` can have been faster.
        if s.store.get().is_some() {
            return;
        }
        match tried {
            // Only a restart helps, as it says already.
            Err(Failure::Settings(_)) => return,
            Err(e) => s.did_not_open(tried_again(&e)),
            Ok(()) => {}
        }
    }
}

impl Service {
    pub(super) fn storage_error(&self) -> Option<String> {
        self.known_error().clone()
    }
    fn known_error(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.storage_error.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Another reason than the last one is news, for the log too.
    fn did_not_open(&self, why: String) {
        let mut known = self.known_error();
        if known.as_ref() != Some(&why) {
            tracing::error!(error = %why, "webhook storage unavailable; mutations disabled");
            *known = Some(why);
        }
    }
    /// The store is open, whoever opened it.
    pub(super) fn opened(&self) {
        if self.known_error().take().is_some() {
            tracing::info!(path = %self.config.storage_path, "webhook storage is open now; the stored watches go on");
        }
    }
    /// Makes no store: somebody who moved the file away may be about to put a
    /// backup in its place. Until then nothing is stored.
    async fn open_if_there(self: Arc<Self>) -> Result<()> {
        let path = &self.config.storage_path;
        if Path::new(path)
            .try_exists()
            .map_err(|e| unopened(path, e.into()))?
        {
            return self.open_for_polling().await;
        }
        self.known_error().take();
        Ok(())
    }
}

/// Opens the store of a worker without webhooks. The error of one that is there
/// says what to do about it.
pub(super) fn open(config: &WebhookConfig) -> Result<Store> {
    validate_config(config).map_err(|e| Failure::Settings(e.to_string()))?;
    let path = &config.storage_path;
    let stored = Path::new(path).try_exists().unwrap_or(true);
    Store::open(Path::new(path)).map_err(|e| match e {
        Failure::InUse(_) => e,
        e if stored => unopened(path, e),
        e => e,
    })
}

/// Whether the file at `path` holds something to go on with. One that cannot be
/// read counts as if it did, or its watches would end without a word. Opening
/// it then says what is wrong, or puts it right: only a writer can finish what
/// a killed process was writing, and bring an older file up to date.
fn left_behind(path: &Path) -> Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    Ok(match Store::inspect(path) {
        Ok(d) => !d.watches.is_empty() || !d.jobs.is_empty(),
        Err(e) => {
            tracing::warn!(error = %e, path = %path.display(), "the stored watches cannot be read as they are; opening the store");
            true
        }
    })
}

/// What people read when the watches are there and cannot be reached.
fn unopened(path: &str, e: Failure) -> Failure {
    Failure::Unopened(format!(
        "the watches are stored in {path}, which cannot be opened ({e}). Nothing in it was changed, and this worker looks at none of its pull requests. Remove that cause, or move a backup into the place of a broken file, then call github::pr::watch or restart the worker. To start without these watches, move the file away first"
    ))
}
