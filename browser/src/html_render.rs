//! The Chromium side of `browser::render-html`: pictures of documents that
//! somebody else wrote, each in a page of its own, in a browser that only
//! this uses and that has no way out.
//!
//! Two pages are drawn at a time, each in its own Chromium. One that drew its
//! page draws the next, in a new context, once nothing of the page is left in
//! it; one whose page crashed, never ended or ate the machine's memory is ended
//! with it.

mod page;
mod sealed;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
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
/// How long the end of the pages being drawn may take when the worker stops.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);
/// The browser of a worker killed just now may take seconds to end, when its
/// page never does: its folder is looked at again this much later.
const SWEEP_AGAIN: Duration = Duration::from_secs(60);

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
    turns: Arc<Semaphore>,
    idle: Arc<Idle>,
    closed: watch::Sender<bool>,
}

/// Its turn is over when the call and its browser both let go of it: what the
/// page held is free by then.
type Turn = Arc<OwnedSemaphorePermit>;

/// A browser that waits for a page, and since when.
type Idle = Mutex<Vec<(Sealed, Instant)>>;

impl Default for Renderer {
    fn default() -> Self {
        Self {
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            idle: Arc::default(),
            closed: watch::Sender::new(false),
        }
    }
}

fn lock(idle: &Idle) -> std::sync::MutexGuard<'_, Vec<(Sealed, Instant)>> {
    idle.lock().unwrap_or_else(|p| p.into_inner())
}

/// Clears the folders of browsers whose worker was killed. For the worker's
/// start.
pub async fn sweep() {
    for wait in [Duration::ZERO, SWEEP_AGAIN] {
        tokio::time::sleep(wait).await;
        let _ = tokio::task::spawn_blocking(sealed::sweep).await;
    }
}

impl Renderer {
    /// Draws one page. A caller that goes away takes its page with it: the
    /// browser is this future's own, and ends when it drops. So it is when
    /// the worker stops.
    pub async fn render(&self, config: &WorkerConfig, job: &Job) -> Result<Rendered, String> {
        let mut closed = self.closed.subscribe();
        tokio::select! {
            biased;
            _ = closed.wait_for(|closed| *closed) => {
                Err("stopping: the browser worker is stopping; try again once it is back".into())
            }
            drawn = self.draw(config, job) => drawn,
        }
    }

    async fn draw(&self, config: &WorkerConfig, job: &Job) -> Result<Rendered, String> {
        let turn = tokio::time::timeout(QUEUE, self.turns.clone().acquire_owned()).await;
        let Ok(Ok(turn)) = turn else {
            return Err(format!(
                "busy: other pages took all of {} s; try again",
                QUEUE.as_secs()
            ));
        };
        let browser = self.take(config, &Arc::new(turn)).await?;
        let mut context = None;
        // All of it in the page's time: a browser that waited here for this
        // page may answer nothing any more.
        let drawing = async {
            let context = context.insert(browser.open_context().await?);
            page::draw(&browser, context, job).await
        };
        let (drawn, spent) = tokio::select! {
            drawn = drawing => (drawn, false),
            () = browser.eats_too_much() => (Err(format!(
                "too_much_memory: the page took over {} MiB",
                sealed::MAX_MEMORY / (1024 * 1024)
            )), true),
            () = tokio::time::sleep(Duration::from_millis(job.timeout_ms)) => (Err(format!(
                "timeout: the page wasn't drawn in {} ms",
                job.timeout_ms
            )), true),
        };
        let clean = match &context {
            Some(context) if !spent => browser.forget(context).await,
            _ => false,
        };
        if clean {
            self.keep(browser);
        } else {
            browser.end().await;
        }
        drawn
    }

    async fn take(&self, config: &WorkerConfig, turn: &Turn) -> Result<Sealed, String> {
        loop {
            let Some((mut browser, _)) = lock(&self.idle).pop() else {
                return Sealed::launch(config, turn).await;
            };
            if browser.serves(config) {
                browser.set_turn(Some(turn.clone()));
                return Ok(browser);
            }
        }
    }

    fn keep(&self, mut browser: Sealed) {
        {
            let mut idle = lock(&self.idle);
            // `close` says so before it takes those that wait.
            if *self.closed.borrow() {
                return;
            }
            browser.set_turn(None);
            idle.push((browser, Instant::now()));
        }
        let idle = Arc::downgrade(&self.idle);
        tokio::spawn(async move {
            tokio::time::sleep(LINGER).await;
            if let Some(idle) = idle.upgrade() {
                // One that drew since then has a later timer of its own.
                lock(&idle).retain(|(_, since)| since.elapsed() < LINGER);
            }
        });
    }

    /// The worker stops: ends every browser, with the page it draws, and
    /// refuses the calls that wait or come later. Nothing of them is left
    /// when it returns.
    pub async fn close(&self) {
        self.closed.send_replace(true);
        let idle = std::mem::take(&mut *lock(&self.idle));
        for (browser, _) in idle {
            browser.end().await;
        }
        // Each turn comes back when its browser is gone.
        let all = self.turns.acquire_many(AT_ONCE as u32);
        if tokio::time::timeout(CLOSE_TIMEOUT, all).await.is_err() {
            tracing::warn!("a browser that drew a page didn't end in time");
        }
    }
}
