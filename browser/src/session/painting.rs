//! A headless Chromium window can draw less often between calls without
//! telling the site it went into the background.

use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::browser::{
    Bounds, GetWindowForTargetParams, SetWindowBoundsParams, WindowId, WindowState,
};
use tokio::sync::{Mutex, Notify};
use tokio::time::timeout;

use super::{BrowserEngine, Session, SessionKind, Sessions, cdp_emulation, cdp_page, runtime};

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

pub(super) fn can_rest(kind: SessionKind, headless: bool, engine: BrowserEngine) -> bool {
    headless && kind == SessionKind::Launched && engine == BrowserEngine::Chromium
}

impl Painting {
    pub(super) fn busy(&self) -> bool {
        self.working.load(Ordering::Acquire) != 0
    }
}

impl Session {
    pub(super) async fn rest_when_idle(self: Arc<Self>, sessions: Arc<Sessions>) {
        let changed = &self.painting.changed;
        loop {
            if self.watched() || self.painting.busy() {
                changed.notified().await;
                continue;
            }
            if timeout(REST_AFTER, changed.notified()).await.is_ok() {
                continue;
            }
            self.rest(&sessions).await;
            // A download or sound can start without anyone calling the tab.
            while self.painting.minimized.lock().await.is_some() {
                if sessions.busy_for_sleep(&self) {
                    self.resume_painting(&sessions).await;
                    if self.painting.minimized.lock().await.is_none() {
                        break;
                    }
                }
                changed.notified().await;
            }
        }
    }

    pub(crate) async fn resting(&self) -> bool {
        self.painting.minimized.lock().await.is_some()
    }

    async fn rest(&self, sessions: &Sessions) {
        let mut minimized = self.painting.minimized.lock().await;
        if minimized.is_some() || sessions.busy_for_sleep(self) || sessions.may_share_window(self) {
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
        if window.bounds.window_state != Some(WindowState::Normal) || sessions.busy_for_sleep(self)
        {
            return;
        }

        // Focus emulation belongs to a CDP session. This is its only user
        // on our connection. Turning it off leaves any other client's on.
        if !matches!(
            timeout(WAKE_LIMIT, self.emulate_focus(true)).await,
            Ok(Ok(()))
        ) || sessions.busy_for_sleep(self)
        {
            let _ = timeout(WAKE_LIMIT, self.emulate_focus(false)).await;
            return;
        }
        // If Chromium took the command but its answer was lost, restore it too.
        if let Ok(Err(error)) = timeout(
            WAKE_LIMIT,
            self.window_state(window.window_id, WindowState::Minimized),
        )
        .await
        {
            let _ = timeout(WAKE_LIMIT, self.emulate_focus(false)).await;
            tracing::debug!(session_id = %self.id, %error, "leaving the window open");
            return;
        }
        *minimized = Some(window.window_id);
        sessions.previews.cast_changed(&self.id);
        // A viewer's seed read must never get the picture from before the rest.
        self.forget_pictures();
        self.frames.send_replace(None);
    }

    async fn emulate_focus(&self, enabled: bool) -> Result<(), String> {
        self.page
            .execute(cdp_emulation::SetFocusEmulationEnabledParams::new(enabled))
            .await
            .map(|_| ())
            .map_err(|e| format!("could not change focus emulation: {e}"))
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

    pub(super) async fn start_work(self: &Arc<Self>, sessions: &Sessions) -> ActiveSession {
        self.painting.working.fetch_add(1, Ordering::AcqRel);
        let work = ActiveSession(self.clone());
        self.resume_painting(sessions).await;
        work
    }

    /// Never fails the call that needs the page: a page that is stuck in a
    /// script doesn't paint, and calls are how one gets out of that.
    async fn resume_painting(&self, sessions: &Sessions) {
        let mut minimized = self.painting.minimized.lock().await;
        let Some(id) = *minimized else {
            return;
        };
        let restored = timeout(WAKE_LIMIT, self.window_state(id, WindowState::Normal)).await;
        if !matches!(restored, Ok(Ok(()))) {
            // The next caller tries again.
            tracing::debug!(session_id = %self.id, ?restored, "the window stays minimized");
            return;
        }
        *minimized = None;
        sessions.previews.cast_changed(&self.id);
        let painted = timeout(WAKE_LIMIT, async {
            self.emulate_focus(false).await?;
            // A navigation can destroy the first context.
            if self.wait_for_paint().await.is_err() {
                self.wait_for_paint().await?;
            }
            Ok::<_, String>(())
        })
        .await;
        if !matches!(painted, Ok(Ok(()))) {
            tracing::debug!(session_id = %self.id, ?painted, "going on without a fresh picture");
        }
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
    fn only_our_headless_chromium_windows_can_rest() {
        use BrowserEngine::{Chromium, Lightpanda, Obscura};
        use SessionKind::{Attached, Launched};

        assert!(can_rest(Launched, true, Chromium));
        assert!(!can_rest(Launched, false, Chromium));
        assert!(!can_rest(Attached { owns_page: false }, true, Chromium));
        assert!(!can_rest(Attached { owns_page: true }, true, Chromium));
        assert!(!can_rest(Launched, true, Lightpanda));
        assert!(!can_rest(Launched, true, Obscura));
    }
}
