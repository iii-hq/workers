//! A sleeping page belongs to one Tab, whose profile never changes. Nothing
//! here is part of TabRecord, event payloads or the session's public state.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde::Deserialize;

use super::{Session, Sessions, Tab, cdp_page, origin_policy_for};

#[derive(Deserialize)]
pub(super) struct SavedPage {
    origin: String,
    scroll: [f64; 2],
    entries: String,
}

impl SavedPage {
    /// UTF-8 bytes of the JSON key/value pairs, per sleeping tab.
    pub(super) const MAX_STORAGE_BYTES: usize = 1024 * 1024;

    pub(super) fn from_answer(answer: serde_json::Value) -> Option<Self> {
        let page: Self = serde_json::from_value(answer).ok()?;
        (page.entries.len() <= Self::MAX_STORAGE_BYTES).then_some(page)
    }

    pub(super) fn matches(&self, url: &str) -> bool {
        url::Url::parse(url).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https")
                && url.origin().ascii_serialization() == self.origin
        })
    }

    fn clear_storage(&mut self, url: &str) {
        if self.matches(url) {
            self.entries = "[]".into();
        }
    }

    async fn install(&self, session: &Session) -> Option<cdp_page::ScriptIdentifier> {
        // Quote the JSON as data. Even a key containing script source or an
        // unpaired surrogate has to survive the round trip literally.
        let data = serde_json::to_string(&(&self.origin, self.scroll, &self.entries)).ok()?;
        let script = cdp_page::AddScriptToEvaluateOnNewDocumentParams::builder()
            .source(format!("({})({data})", include_str!("resume.js")))
            .world_name("iii-resume")
            .build()
            .ok()?;
        Some(session.page.execute(script).await.ok()?.result.identifier)
    }
}

impl Tab {
    pub(super) fn remember(&self, page: Option<SavedPage>) {
        *self.saved_page.lock().unwrap_or_else(|p| p.into_inner()) = page;
    }
}

impl Sessions {
    /// Clearing a site in one tab must also reach sleeping tabs of that
    /// profile. A private or attached tab has its own storage.
    pub(crate) async fn clear_sleeping_storage(&self, tab: &Tab, url: &str) {
        if !tab.persists() {
            return;
        }
        let _guard = self.activate_lock.lock().await;
        for other in self.tabs_of(tab.profile_id()) {
            if let Some(page) = other
                .saved_page
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .as_mut()
            {
                page.clear_storage(url);
            }
        }
    }

    /// The caller's timeout must not leave a sign-in script installed on a
    /// live target. Run through removal, even when the caller goes away.
    pub(super) async fn reopen(self: Arc<Self>, tab: Arc<Tab>) -> Result<Arc<Session>, String> {
        let _opening = tab.opening.lock().await;
        if let Some(live) = self.get(&tab.id) {
            live.touch();
            return Ok(live);
        }
        // Before wake: the blank page it opens reports its own address.
        let url = tab.url();
        let restores = url != "about:blank" && !url.is_empty();
        let (session, turn) = self.wake(&tab, None, restores).await?;
        let Some(turn) = turn.filter(|_| restores) else {
            return Ok(session);
        };
        let saved = tab
            .saved_page
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take();
        let script = match saved {
            Some(page)
                if page.matches(&url) && origin_policy_for(&self.config.load(), &url).access =>
            {
                let Some(id) = page.install(&session).await else {
                    self.discard_target(&session, Some(page)).await;
                    return Err("could not restore the sleeping page".to_string());
                };
                Some(id)
            }
            _ => None,
        };
        // The viewer can size and show the page now. Other callers wait
        // through the removal of the one-use script.
        let opened = session.clone();
        opened.resuming.store(script.is_some(), Ordering::Relaxed);
        tokio::spawn(async move {
            self.restore_page(&opened, &url, turn, script).await;
            opened.resuming.store(false, Ordering::Relaxed);
            opened.restoring.send_replace(false);
        });
        Ok(session)
    }

    async fn restore_page(
        self: &Arc<Self>,
        session: &Arc<Session>,
        url: &str,
        turn: super::NavigationTurn,
        script: Option<cdp_page::ScriptIdentifier>,
    ) {
        session.clear_navigation_error();
        let navigation = session.navigate_in_turn(url, turn).await;
        let _ = session.take_navigation_error();
        if let Some(id) = script
            && session
                .page
                .execute(cdp_page::RemoveScriptToEvaluateOnNewDocumentParams::new(id))
                .await
                .is_err()
        {
            self.discard_target(session, None).await;
            return;
        }
        if matches!(navigation, Ok(None)) {
            let wait = std::time::Duration::from_millis(self.config.load().default_timeout_ms);
            let _ = tokio::time::timeout(wait, session.page.wait_for_navigation()).await;
        }
    }

    async fn discard_target(self: &Arc<Self>, session: &Arc<Session>, saved: Option<SavedPage>) {
        let _guard = self.activate_lock.lock().await;
        if self
            .get(&session.id)
            .is_some_and(|live| Arc::ptr_eq(&live, session))
        {
            session.tab.remember(saved);
            self.sleep_inner(&session.id, "stopped").await;
            self.close_browser_if_idle(session.tab.profile_id(), None)
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_same_web_origin_can_have_the_storage_back() {
        let mut page = SavedPage {
            origin: "https://example.org".into(),
            scroll: [0., 0.],
            entries: r#"[["key","value"]]"#.into(),
        };
        assert!(page.matches("https://example.org:443/other"));
        assert!(!page.matches("https://example.org:8080/"));
        assert!(!page.matches("http://example.org/"));
        assert!(!page.matches("https://example.org@elsewhere.org/"));
        assert!(!page.matches("https://sub.example.org/"));
        page.clear_storage("https://example.org:8080/");
        assert_ne!(page.entries, "[]");
        page.clear_storage("https://example.org/a");
        assert_eq!(page.entries, "[]");
        page.origin = "null".into();
        assert!(!page.matches("data:text/html,hi"));
        assert!(!page.matches("file:///page"));
    }
}
