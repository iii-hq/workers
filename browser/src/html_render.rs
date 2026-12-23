//! The Chromium side of `browser::render-html`: pictures of documents that
//! somebody else wrote, each in a page of its own, in a browser that only
//! this uses and that has no way out.
//!
//! Two pages are drawn at a time, each in its own Chromium. One that drew its
//! page draws the next, in a new context; one whose page crashed, never ended
//! or ate the machine's memory is ended with it.

mod page;
mod sealed;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::config::WorkerConfig;
use crate::functions::render_html::{Job, PageError, PageSize};
use sealed::Sealed;

/// Pages drawn at the same time.
const AT_ONCE: usize = 2;
/// How long a call waits for its turn: longer than the pages before it can
/// take, unless they are many.
const QUEUE: Duration = Duration::from_secs(90);
/// How long a browser with nothing to draw is kept: a caller that draws a
/// screen after each change finds it warm.
const LINGER: Duration = Duration::from_secs(30);

/// A drawn page.
pub struct Rendered {
    /// The picture, base64.
    pub data: String,
    pub width: u32,
    pub height: u32,
    pub page: PageSize,
    pub measured: Option<Value>,
    pub errors: Vec<PageError>,
}

/// The browsers that draw pages, and whose turn it is.
pub struct Renderer {
    /// First come, first served.
    turns: Semaphore,
    idle: Arc<Idle>,
}

/// A browser that waits for a page, and since when.
type Idle = Mutex<Vec<(Sealed, Instant)>>;

impl Default for Renderer {
    fn default() -> Self {
        Self {
            turns: Semaphore::new(AT_ONCE),
            idle: Arc::default(),
        }
    }
}

fn lock(idle: &Idle) -> std::sync::MutexGuard<'_, Vec<(Sealed, Instant)>> {
    idle.lock().unwrap_or_else(|p| p.into_inner())
}

impl Renderer {
    /// Draws one page. A caller that goes away takes its page with it: the
    /// browser is this future's own, and ends when it drops.
    pub async fn render(&self, config: &WorkerConfig, job: &Job) -> Result<Rendered, String> {
        let turn = tokio::time::timeout(QUEUE, self.turns.acquire()).await;
        let Ok(Ok(_turn)) = turn else {
            return Err(format!(
                "busy: other pages took all of {} s; try again",
                QUEUE.as_secs()
            ));
        };
        let browser = self.take(config).await?;
        let context = browser
            .call(
                "Target.createBrowserContext",
                json!({ "disposeOnDetach": true }),
            )
            .await
            .map_err(|e| format!("failed to open a render context: {e}"))?;
        let context = context["browserContextId"]
            .as_str()
            .ok_or("failed to open a render context: Chromium gave none")?;
        let (drawn, spent) = tokio::select! {
            drawn = page::draw(&browser, context, job) => (drawn, false),
            () = browser.eats_too_much() => (Err(format!(
                "too_much_memory: the page took over {} MiB",
                sealed::MAX_MEMORY / (1024 * 1024)
            )), true),
            () = tokio::time::sleep(Duration::from_millis(job.timeout_ms)) => (Err(format!(
                "timeout: the page wasn't drawn in {} ms",
                job.timeout_ms
            )), true),
        };
        if !spent && browser.dispose(context).await {
            self.keep(browser);
        } else {
            // Before the turn passes on: what the page held is free by then.
            let _ = tokio::task::spawn_blocking(move || drop(browser)).await;
        }
        drawn
    }

    async fn take(&self, config: &WorkerConfig) -> Result<Sealed, String> {
        loop {
            let Some((browser, _)) = lock(&self.idle).pop() else {
                return Sealed::launch(config).await;
            };
            if browser.serves(config) {
                return Ok(browser);
            }
        }
    }

    fn keep(&self, browser: Sealed) {
        lock(&self.idle).push((browser, Instant::now()));
        let idle = Arc::downgrade(&self.idle);
        tokio::spawn(async move {
            tokio::time::sleep(LINGER).await;
            if let Some(idle) = idle.upgrade() {
                // One that drew since then has a later timer of its own.
                lock(&idle).retain(|(_, since)| since.elapsed() < LINGER);
            }
        });
    }

    /// Ends the browsers that wait for a page.
    pub fn close(&self) {
        lock(&self.idle).clear();
    }
}
