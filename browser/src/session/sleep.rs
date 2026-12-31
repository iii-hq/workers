//! Automatic sleep needs a fresh yes from the page and from the worker.
//! Explicit close, expiry and clearing browsing data never ask.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::web_audio;
use futures::StreamExt;

use super::resume::SavedPage;
use super::{Page, Session, SessionKind, Sessions, cdp_page, runtime};
use crate::recorder::Recording;

const WORLD: &str = "iii-sleep";
const PROBE: Duration = Duration::from_millis(500);

/// A few busy tabs can overlap without letting a site pin unlimited pages.
/// Zero still disables opening tabs.
pub(crate) fn hard_limit(target: u64) -> u64 {
    if target == 0 {
        0
    } else {
        target.saturating_add(4)
    }
}

pub(super) async fn arm(page: &Page) {
    if let Ok(script) = cdp_page::AddScriptToEvaluateOnNewDocumentParams::builder()
        .source(include_str!("sleep.js"))
        .world_name(WORLD)
        .run_immediately(true)
        .build()
    {
        // Missing guard => no answer => keep the page.
        let _ = page.execute(script).await;
    }
}

// Games and calls can play sound with no audio or video element.
pub(super) async fn watch_audio(session: &Arc<Session>) -> Option<tokio::task::JoinHandle<()>> {
    let page = &session.page;
    let mut created = page
        .event_listener::<web_audio::EventContextCreated>()
        .await
        .ok()?;
    let mut changed = page
        .event_listener::<web_audio::EventContextChanged>()
        .await
        .ok()?;
    let mut gone = page
        .event_listener::<web_audio::EventContextWillBeDestroyed>()
        .await
        .ok()?;
    page.execute(web_audio::EnableParams::default())
        .await
        .ok()?;
    let session = session.clone();
    Some(tokio::spawn(async move {
        let mut running = HashSet::new();
        loop {
            tokio::select! {
                biased;
                Some(event) = created.next() => {
                    if event.context.context_state == web_audio::ContextState::Running {
                        running.insert(event.context.context_id.clone());
                    }
                }
                Some(event) = changed.next() => {
                    if event.context.context_state == web_audio::ContextState::Running {
                        running.insert(event.context.context_id.clone());
                    } else {
                        running.remove(&event.context.context_id);
                    }
                }
                Some(event) = gone.next() => { running.remove(&event.context_id); }
                else => break,
            }
            let playing = !running.is_empty();
            if session.playing_audio.swap(playing, Ordering::Relaxed) != playing {
                session.painting.changed.notify_one();
            }
        }
    }))
}

async fn timely<T>(question: impl Future<Output = Option<T>>) -> Option<T> {
    tokio::time::timeout(PROBE, question).await.ok().flatten()
}

enum Answer {
    Empty,
    Remember(SavedPage),
}

async fn ask(page: &Page, remember: bool) -> Option<Answer> {
    let world = cdp_page::CreateIsolatedWorldParams::builder()
        .frame_id(page.mainframe().await.ok()??)
        .world_name(WORLD)
        .build()
        .ok()?;
    let context = page.execute(world).await.ok()?.result.execution_context_id;
    let question = runtime::EvaluateParams::builder()
        .context_id(context)
        .expression(format!(
            "globalThis.prepareSleep({remember}, {})",
            SavedPage::MAX_STORAGE_BYTES
        ))
        .silent(true)
        .return_by_value(true)
        .build()
        .ok()?;
    decision(page.execute(question).await.ok()?.result.result.value?)
}

fn decision(answer: serde_json::Value) -> Option<Answer> {
    if answer.as_bool() == Some(true) {
        Some(Answer::Empty)
    } else {
        SavedPage::from_answer(answer).map(Answer::Remember)
    }
}

pub(super) struct Ready {
    session: Arc<Session>,
    last_used: i64,
    generation: u64,
    answer: Answer,
}

impl Ready {
    pub(super) fn current(&self, sessions: &Sessions) -> bool {
        let s = &self.session;
        s.last_used_ms() == self.last_used
            && s.generation() == self.generation
            && sessions
                .get(&s.id)
                .is_some_and(|live| Arc::ptr_eq(&live, s))
            && !sessions.busy_for_sleep(s)
            && match &self.answer {
                Answer::Empty => true,
                Answer::Remember(page) => page.matches(&s.tab.url()),
            }
    }

    /// Called under activate_lock. Recheck after waiting for the page (or
    /// other pages of the profile) before taking this exact session away.
    pub(super) async fn sleep(self, sessions: &Arc<Sessions>, reason: &str) -> bool {
        if !self.current(sessions) {
            return false;
        }
        let tab = &self.session.tab;
        let Ok(_opening) = tab.opening.try_lock() else {
            return false;
        };
        if tab.last_used_ms() != self.last_used {
            return false;
        }
        if reason == "make_room" {
            tab.slept_because(Some(super::AsleepBecause::MakeRoom));
        }
        if let Answer::Remember(page) = self.answer {
            tab.remember(Some(page));
        }
        sessions.sleep_inner(&tab.id, reason).await;
        true
    }
}

/// It would lose what it had, its address, or the call that waits for it. A page
/// that has all it had can go on loading for as long as it likes.
fn is_coming_back(session: &Session) -> bool {
    let is_waited_for = || session.restoring.receiver_count() > 0;
    session.resuming.load(Ordering::Relaxed)
        || (*session.restoring.borrow() && (is_waited_for() || session.tab.url() == "about:blank"))
}

impl Sessions {
    pub(super) fn busy_for_sleep(&self, session: &Session) -> bool {
        self.is_needed(session)
            || is_coming_back(session)
            || (session.painting.busy()
                && super::painting::can_rest(session.kind, session.headless, session.engine()))
            || session.tab.opening.try_lock().is_err()
            || session.playing_audio.load(Ordering::Relaxed)
            || !session
                .recording
                .try_lock()
                .is_ok_and(|r| r.as_ref().is_none_or(Recording::over))
            || session.navigation_lock.try_lock().is_err()
            || session
                .tab
                .downloads
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .iter()
                .any(|d| d.state == "in_progress")
    }

    pub(super) async fn prepare_sleep(&self, session: &Arc<Session>) -> Option<Ready> {
        let mut ready = Ready {
            session: session.clone(),
            last_used: session.last_used_ms(),
            generation: session.generation(),
            answer: Answer::Empty,
        };
        if !ready.current(self) {
            return None;
        }
        // Releasing an adopted tab leaves its page open in the other browser.
        if session.kind != (SessionKind::Attached { owns_page: false }) {
            ready.answer = timely(ask(&session.page, session.tab.persists())).await?;
        }
        Some(ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_veto_or_an_incomplete_snapshot_keeps_the_tab() {
        use serde_json::json;

        for answer in [json!(null), json!(false), json!({"scroll": [0, 0]})] {
            assert!(decision(answer).is_none());
        }
        let oversized = "a".repeat(SavedPage::MAX_STORAGE_BYTES + 1);
        assert!(
            decision(
                json!({"scroll": [0, 0], "origin": "https://example.org", "entries": oversized})
            )
            .is_none()
        );
        assert!(matches!(decision(json!(true)), Some(Answer::Empty)));
        assert!(matches!(
            decision(json!({"scroll": [10, 20], "origin": "https://example.org", "entries": "[]"})),
            Some(Answer::Remember(_))
        ));
    }

    #[tokio::test(start_paused = true)]
    async fn only_a_timely_answer_counts() {
        assert_eq!(timely(async { Some(true) }).await, Some(true));
        assert_eq!(timely(async { None::<bool> }).await, None);
        assert_eq!(
            timely(async {
                tokio::time::sleep(PROBE * 2).await;
                Some(true)
            })
            .await,
            None
        );
    }

    #[test]
    fn extra_tabs_are_bounded() {
        assert_eq!(hard_limit(4), 8);
        assert_eq!(hard_limit(0), 0);
        assert_eq!(hard_limit(u64::MAX), u64::MAX);
    }
}
