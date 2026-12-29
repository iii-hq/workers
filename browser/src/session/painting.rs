//! Each of our Chromium tabs has a window of its own. Minimizing that
//! window stops animation frames, but leaves the page and its timers alive.

use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::browser::{
    Bounds, GetWindowForTargetParams, SetWindowBoundsParams, WindowId, WindowState,
};
use tokio::sync::{Mutex, Notify};
use tokio::time::timeout;

use super::{Session, cdp_page, runtime};

// Leave enough time between two steps of an agent to avoid waking the page
// for every screenshot or click.
const REST_AFTER: Duration = Duration::from_secs(120);
const WAKE_LIMIT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Painting {
    working: AtomicUsize,
    pub(super) changed: Notify,
    // Held through both transitions. A second caller waits for the same paint.
    minimized: Mutex<Option<WindowId>>,
}

/// Keeps the page drawing for the entire call, even when a run or handoff
/// lasts longer than REST_AFTER. Cancellation releases it too.
pub struct ActiveSession(Arc<Session>);

impl Deref for ActiveSession {
    type Target = Arc<Session>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for ActiveSession {
    fn drop(&mut self) {
        if self.painting.working.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.painting.changed.notify_one();
        }
    }
}

impl Painting {
    fn idle(&self, watched: bool) -> bool {
        !watched && self.working.load(Ordering::Acquire) == 0
    }
}

impl Session {
    pub(super) fn working(self: &Arc<Self>) -> ActiveSession {
        self.painting.working.fetch_add(1, Ordering::AcqRel);
        ActiveSession(self.clone())
    }

    pub(super) async fn rest_when_idle(self: Arc<Self>) {
        let painting = &self.painting;
        loop {
            if !painting.idle(self.watched()) {
                painting.changed.notified().await;
                continue;
            }
            if timeout(REST_AFTER, painting.changed.notified())
                .await
                .is_err()
            {
                self.rest().await;
                painting.changed.notified().await;
            }
        }
    }

    async fn rest(&self) {
        let mut minimized = self.painting.minimized.lock().await;
        if minimized.is_some() || !self.painting.idle(self.watched()) {
            return;
        }
        let Ok(Ok(window)) = timeout(
            WAKE_LIMIT,
            self.page.execute(GetWindowForTargetParams::default()),
        )
        .await
        else {
            return;
        };
        // Leave a person's fullscreen, maximized or already minimized window alone.
        if window.bounds.window_state != Some(WindowState::Normal)
            || !self.painting.idle(self.watched())
        {
            return;
        }
        // If Chromium took the command but its answer was lost, restore it too.
        if let Ok(Err(error)) = timeout(
            WAKE_LIMIT,
            self.window_state(window.window_id, WindowState::Minimized),
        )
        .await
        {
            tracing::debug!(session_id = %self.id, %error, "leaving the window open");
            return;
        }
        *minimized = Some(window.window_id);
        // A viewer's seed read must never get the picture from before the rest.
        *self.latest_frame.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.frames.send_replace(None);
    }

    async fn window_state(&self, id: WindowId, state: WindowState) -> Result<(), String> {
        let bounds = Bounds {
            window_state: Some(state),
            ..Default::default()
        };
        self.page
            .execute(SetWindowBoundsParams::new(id, bounds))
            .await
            .map(|_| ())
            .map_err(|e| format!("could not change the browser window: {e}"))
    }

    pub(super) async fn start_work(self: &Arc<Self>) -> Result<ActiveSession, String> {
        let work = self.working();
        let mut minimized = self.painting.minimized.lock().await;
        if let Some(id) = *minimized {
            // On timeout or cancellation leave the marker for the next caller.
            timeout(WAKE_LIMIT, async {
                self.window_state(id, WindowState::Normal).await?;
                // A visibility handler can reload and destroy the first context.
                if self.wait_for_paint().await.is_err() {
                    self.wait_for_paint().await?;
                }
                Ok::<_, String>(())
            })
            .await
            .map_err(|_| "the browser window did not resume painting in time")??;
            *minimized = None;
        }
        Ok(work)
    }

    async fn wait_for_paint(&self) -> Result<(), String> {
        // Run apart from the site's scripts. The first frame lets them update
        // the canvas and DOM. The second comes after Chromium has painted it.
        let frame = self
            .page
            .mainframe()
            .await
            .map_err(|e| e.to_string())?
            .ok_or("no main frame while restoring the browser window")?;
        let mut world = cdp_page::CreateIsolatedWorldParams::new(frame);
        world.world_name = Some("iii-paint".into());
        let context = self.page.execute(world).await.map_err(|e| e.to_string())?;
        let paint = runtime::EvaluateParams::builder()
            .context_id(context.execution_context_id)
            .expression(
                "new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)))",
            )
            .await_promise(true)
            .build()?;
        self.page
            .evaluate_expression(paint)
            .await
            .map(|_| ())
            .map_err(|e| format!("the page did not paint: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unwatched_page_with_no_work_can_rest() {
        let painting = Painting::default();
        assert!(painting.idle(false));
        assert!(!painting.idle(true));
        painting.working.store(1, Ordering::Release);
        assert!(!painting.idle(false));
        assert!(!painting.idle(true));
    }
}
