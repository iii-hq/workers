//! The Chromium side of `browser::render-html`: pictures of documents that
//! somebody else wrote, each in a page of its own, in a browser that only
//! this uses and that has no way out.
//!
//! Two pages are drawn at a time where there is memory for both, each in its
//! own Chromium. One that drew its page draws the next, in a new context, once
//! nothing of the page is left in it; one whose page crashed, never ended or
//! took more memory than it may is ended with it.

mod page;
mod pinned;
mod room;
mod sandbox;
mod sealed;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};
use tokio::time::Instant;

use crate::config::{RenderChromium, WorkerConfig};
use crate::functions::render_html::{Job, PageError, PageSize};
use pinned::Pinned;
use sealed::{Kind, Sealed};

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
    /// Held by the one that takes the next turn: it may wait for the page
    /// being drawn to leave it the memory.
    next: tokio::sync::Mutex<()>,
    idle: Arc<Idle>,
    closed: watch::Sender<bool>,
    /// The memory that is free.
    free: Free,
}

type Free = Box<dyn Fn() -> Option<u64> + Send + Sync>;

/// Its turn is over when the call and its browser both let go of it: what the
/// page held is free by then.
type Turn = Arc<OwnedSemaphorePermit>;

/// A browser that waits for a page, and since when.
type Idle = Mutex<Vec<(Sealed, Instant)>>;

impl Default for Renderer {
    fn default() -> Self {
        Self {
            turns: Arc::new(Semaphore::new(AT_ONCE)),
            next: Default::default(),
            idle: Arc::default(),
            closed: watch::Sender::new(false),
            free: Box::new(room::free),
        }
    }
}

fn lock(idle: &Idle) -> std::sync::MutexGuard<'_, Vec<(Sealed, Instant)>> {
    idle.lock().unwrap_or_else(|p| p.into_inner())
}

/// Why nothing is drawn by the Chromium `pin` names, if that is so. Reads it
/// whole, but not again while the file is the one that was in order. Only for
/// telling somebody: what draws is read before each start.
pub async fn pin_problem(pin: &RenderChromium) -> Option<String> {
    static IN_ORDER: Mutex<Option<pinned::Mark>> = Mutex::new(None);
    let known = || IN_ORDER.lock().unwrap_or_else(|p| p.into_inner());
    let config = WorkerConfig {
        render_chromium: Some(pin.clone()),
        ..WorkerConfig::default()
    };
    match Pinned::of(&config) {
        Ok(Some(pinned)) if known().as_ref() == Some(&pinned.mark) => None,
        Ok(Some(pinned)) => match pinned.check().await {
            Ok(pinned) => {
                *known() = Some(pinned.mark);
                None
            }
            Err(error) => Some(error),
        },
        Ok(None) => None,
        Err(error) => Some(error),
    }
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
    /// One that takes `free` for the bytes that are free, whatever the machine
    /// has. For the tests.
    #[doc(hidden)]
    pub fn with_free(free: impl Fn() -> Option<u64> + Send + Sync + 'static) -> Self {
        Self {
            free: Box::new(free),
            ..Self::default()
        }
    }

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
        let Ok(turn) = tokio::time::timeout(QUEUE, self.turn(&self.free)).await else {
            return Err(format!(
                "busy: other pages took all of {} s; try again",
                QUEUE.as_secs()
            ));
        };
        let pinned = Pinned::of(config)?;
        // The pinned one draws in its sandbox, whoever asks.
        let kind = if job.sandboxed || pinned.is_some() {
            Kind::Sandboxed
        } else {
            Kind::Any
        };
        let browser = self.take(config, kind, pinned, &turn).await?;
        let mut context = None;
        // All of it in the page's time: a browser that waited here for this
        // page may answer nothing any more.
        let drawing = async {
            let context = context.insert(browser.open_context().await?);
            page::draw(&browser, context, job).await
        };
        let (drawn, spent) = tokio::select! {
            drawn = drawing => (drawn, false),
            eaten = browser.eats_too_much(&self.free) => (Err(eaten), true),
            () = tokio::time::sleep(Duration::from_millis(job.timeout_ms)) => (Err(format!(
                "timeout: the page wasn't drawn in {} ms",
                job.timeout_ms
            )), true),
        };
        // One whose page had no sandbox draws no other.
        let open = matches!(&drawn, Err(why) if why.starts_with("no_sandbox:"));
        let clean = match &context {
            Some(context) if !spent && !open => browser.forget(context).await,
            _ => false,
        };
        if clean {
            self.keep(browser);
        } else {
            browser.end().await;
        }
        drawn
    }

    /// Waits for a turn: beside another page only where `free` has room for
    /// two, else once that one is done.
    async fn turn(&self, free: impl Fn() -> Option<u64>) -> Turn {
        let _next = self.next.lock().await;
        let turn = self.turns.clone().acquire_owned().await;
        if !room::fits_two(free()) {
            let _other = self.turns.acquire().await;
        }
        Arc::new(turn.expect("the turns are never closed"))
    }

    /// The warm one that fits, or a new one: what drew without a sandbox never
    /// gets a page that needs one.
    async fn take(
        &self,
        config: &WorkerConfig,
        kind: Kind,
        pinned: Option<Pinned>,
        turn: &Turn,
    ) -> Result<Sealed, String> {
        let warm = {
            let mut idle = lock(&self.idle);
            let at = idle
                .iter()
                .rposition(|(browser, _)| browser.serves(config, kind, pinned.as_ref()));
            at.map(|at| idle.remove(at).0)
        };
        if warm.is_none() {
            // Their memory is needed for the one that starts.
            let others = std::mem::take(&mut *lock(&self.idle));
            for (browser, _) in others {
                browser.end().await;
            }
        }
        // What a warm one holds is the page's too.
        let held = warm.as_ref().and_then(Sealed::memory).unwrap_or(0);
        room::fits_one((self.free)().map(|free| free + held))?;
        match warm {
            Some(mut browser) => {
                browser.set_turn(Some(turn.clone()));
                Ok(browser)
            }
            None => Sealed::launch(config, kind, pinned, turn).await,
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

#[cfg(test)]
mod tests {
    use super::*;

    // Prevents: two pages that together take more than the machine has.
    #[tokio::test(start_paused = true)]
    async fn a_page_waits_for_the_other_where_there_is_no_room_for_two() {
        const GIB: u64 = 1024 * 1024 * 1024;
        let soon = Duration::from_secs(1);
        let renderer = Renderer::default();
        let roomy = || Some(16 * GIB);
        let tight = || Some(3 * GIB);
        let one = renderer.turn(tight).await;
        let two = tokio::time::timeout(soon, renderer.turn(roomy)).await;
        drop(two.expect("there is room for two"));
        // The one that waits is the next, whatever the later ones find.
        let mut second = std::pin::pin!(renderer.turn(tight));
        assert!(tokio::time::timeout(soon, &mut second).await.is_err());
        let mut third = std::pin::pin!(renderer.turn(roomy));
        assert!(tokio::time::timeout(soon, &mut third).await.is_err());
        drop(one);
        let second = tokio::time::timeout(soon, second).await;
        assert!(second.is_ok(), "the other page is done");
        assert!(tokio::time::timeout(soon, third).await.is_ok());
        // One that gives up leaves the turn to the others.
        let waits = tokio::time::timeout(soon, renderer.turn(tight)).await;
        assert!(waits.is_err());
        drop(second);
        assert!(
            tokio::time::timeout(soon, renderer.turn(tight))
                .await
                .is_ok()
        );
    }
}
