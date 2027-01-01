//! One browser per profile in use: Chromium locks the profile it runs on. This
//! keeps them apart, keeps their number under `max_browsers`, and does what is
//! done to a whole profile (clear it, remove it).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{
    Backing, CLOSE_GRACE, LAUNCH_PATIENCE, Session, SessionKind, Sessions, SharedBrowser,
    lock_if_no_tabs,
};
use crate::config::BrowserEngine;
use crate::profiles::DEFAULT_ID;

/// One profile's browser while it runs. Locked while it launches and until its
/// process is gone, so a profile never has two.
type Slot = tokio::sync::Mutex<Option<Arc<SharedBrowser>>>;

/// The running browsers by the id of their profile.
#[derive(Default)]
pub(super) struct Browsers(Mutex<HashMap<String, Arc<Slot>>>);

impl Browsers {
    pub(super) fn slot(&self, profile: &str) -> Arc<Slot> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(profile.to_string())
            .or_default()
            .clone()
    }

    fn all(&self) -> Vec<(String, Arc<Slot>)> {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .map(|(id, slot)| (id.clone(), slot.clone()))
            .collect()
    }
}

/// Only Chromium has profiles beside the default one.
pub(super) fn engine_check(profile: &str, engine: BrowserEngine) -> Result<(), String> {
    if profile == DEFAULT_ID || engine == BrowserEngine::Chromium {
        return Ok(());
    }
    Err(format!(
        "browser profiles other than \"Default\" need the chromium engine; this browser runs {}",
        engine.as_str()
    ))
}

/// Which profile's browser goes to sleep when there are too many.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Candidate {
    /// Its incognito tabs would be gone for good: after the others.
    has_incognito: bool,
    last_used_ms: i64,
    profile: String,
}

/// Delete `dir` and all in it. Chromium's helpers outlive it by a moment and
/// may still write there, so a failure is tried again for a while.
async fn remove_dir(dir: &Path) -> Result<(), String> {
    const TRIES: u32 = 25;
    for attempt in 1.. {
        match tokio::fs::remove_dir_all(dir).await {
            Ok(()) => break,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) if attempt == TRIES => {
                return Err(format!("removing {} failed: {e}", dir.display()));
            }
            Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
        }
    }
    Ok(())
}

// Whoever launches or closes a browser holds `activate_lock`.
impl Sessions {
    pub async fn browser_running(&self) -> bool {
        for (_, slot) in self.browsers.all() {
            if slot.lock().await.is_some() {
                return true;
            }
        }
        false
    }

    pub(super) async fn running_browsers(&self) -> Vec<Arc<SharedBrowser>> {
        let mut running = Vec::new();
        for (_, slot) in self.browsers.all() {
            running.extend(slot.lock().await.clone());
        }
        running
    }

    /// What the profile's browser runs on, while it runs.
    pub(super) async fn running_engine(&self, profile: &str) -> Option<BrowserEngine> {
        let slot = self.browsers.slot(profile);
        slot.lock().await.as_ref().map(|shared| shared.engine)
    }

    fn has_live_tab(&self, profile: &str) -> bool {
        self.live_sessions()
            .iter()
            .any(|s| s.kind == SessionKind::Launched && s.tab.profile_id() == profile)
    }

    /// [`Self::shutdown_browser_if_idle`] for a caller that waits for the
    /// answer: behind somebody else's launch it is done later.
    pub(super) async fn shutdown_browser_soon(self: &Arc<Self>, profile: &str) {
        let idle = lock_if_no_tabs(&self.activate_lock, || self.has_live_tab(profile));
        match tokio::time::timeout(LAUNCH_PATIENCE, idle).await {
            Ok(Some(_activation)) => self.close_browser_if_idle(profile, None).await,
            Ok(None) => {}
            Err(_) => {
                let (sessions, profile) = (self.clone(), profile.to_string());
                tokio::spawn(
                    async move { sessions.shutdown_browser_if_idle(&profile, None).await },
                );
            }
        }
    }

    /// Close the profile's browser once none of its tabs has a page open,
    /// which also flushes the profile (cookies, storage) to disk.
    pub(super) async fn shutdown_browser_if_idle(&self, profile: &str, deadline: Option<&Arc<()>>) {
        let idle = lock_if_no_tabs(&self.activate_lock, || self.has_live_tab(profile)).await;
        if idle.is_some() {
            self.close_browser_if_idle(profile, deadline).await;
        }
    }

    /// The same for a caller that holds `activate_lock`.
    pub(super) async fn close_browser_if_idle(&self, profile: &str, deadline: Option<&Arc<()>>) {
        if self.has_live_tab(profile) {
            return;
        }
        let slot = self.browsers.slot(profile);
        let mut running = slot.lock().await;
        if let Some(shared) = running.take_if(|shared| {
            shared
                .renders
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .can_close(deadline)
        }) {
            shared.close(CLOSE_GRACE).await;
            tracing::info!(profile, "browser closed (no live tabs)");
        }
    }

    async fn close_browser(&self, profile: &str) {
        let slot = self.browsers.slot(profile);
        let mut running = slot.lock().await;
        if let Some(shared) = running.take() {
            shared.close(CLOSE_GRACE).await;
        }
    }

    pub(super) async fn close_every_browser(&self, grace: Duration) {
        let closing = self.browsers.all().into_iter().map(|(_, slot)| async move {
            let mut running = slot.lock().await;
            if let Some(shared) = running.take() {
                shared.close(grace).await;
            }
        });
        futures::future::join_all(closing).await;
    }

    /// Put other profiles to sleep, the one used longest ago first, until the
    /// browser of `profile` fits under `max_browsers`, too. Not one with a tab somebody
    /// watches or records, or that waits for a person, nor one that is drawing
    /// a PDF.
    pub(super) async fn make_room_for_browser(
        self: &Arc<Self>,
        profile: &str,
    ) -> Result<(), String> {
        let cap = self.config.load().max_browsers.max(1) as usize;
        loop {
            let mut running = Vec::new();
            for (id, slot) in self.browsers.all() {
                if id != profile
                    && let Some(shared) = slot.lock().await.clone()
                {
                    running.push((id, shared));
                }
            }
            if running.len() < cap {
                return Ok(());
            }
            let mut idle = Vec::new();
            for (id, shared) in running {
                idle.extend(self.sleep_candidate(id, &shared));
            }
            idle.sort();
            let mut made_room = false;
            for candidate in idle {
                if self.sleep_profile(&candidate.profile).await {
                    made_room = true;
                    break;
                }
            }
            if !made_room {
                return Err(format!(
                    "{cap} browser profiles are in use, which is the most at once \
                     (`max_browsers`), and somebody is busy in each; close the tabs of one, or \
                     raise max_browsers"
                ));
            }
        }
    }

    /// The profile as one that may go to sleep; None while somebody needs its
    /// browser.
    fn sleep_candidate(&self, profile: String, shared: &Arc<SharedBrowser>) -> Option<Candidate> {
        let free = shared
            .renders
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .can_close(None);
        if !free {
            return None;
        }
        let mut tabs = self.live_sessions();
        tabs.retain(
            |s| matches!(&s.backing, Backing::Shared(browser) if Arc::ptr_eq(browser, shared)),
        );
        for tab in &tabs {
            if self.busy_for_sleep(tab) {
                return None;
            }
        }
        Some(Candidate {
            has_incognito: tabs.iter().any(|s| s.incognito),
            last_used_ms: tabs.iter().map(|s| s.last_used_ms()).max().unwrap_or(0),
            profile,
        })
    }

    /// Check the whole profile first. One busy tab means sleeping its
    /// neighbours would free no browser. Attached tabs run elsewhere.
    async fn sleep_profile(self: &Arc<Self>, profile: &str) -> bool {
        let mut live = self.live_sessions_of(profile);
        live.retain(|session| session.kind == SessionKind::Launched);
        let answers = futures::future::join_all(live.iter().map(|s| self.prepare_sleep(s))).await;
        let Some(ready) = answers.into_iter().collect::<Option<Vec<_>>>() else {
            return false;
        };
        if !ready.iter().all(|page| page.current(self)) {
            return false;
        }
        for page in ready {
            if !page.sleep(self, "make_room").await {
                return false;
            }
        }
        self.close_browser(profile).await;
        true
    }

    fn live_sessions_of(&self, profile: &str) -> Vec<Arc<Session>> {
        let mut live = self.live_sessions();
        live.retain(|s| s.tab.profile_id() == profile);
        live
    }

    /// One profile's "Clear browsing data": close its tabs' pages, quit its
    /// browser, and delete its sign-ins and downloads on disk. The tabs stay
    /// (asleep) and reopen signed out. For the default one, what the other
    /// engines keep goes too, and incognito and attached tabs are closed.
    /// Returns how many tabs were live.
    pub async fn clear_browser_data(self: &Arc<Self>, profile: &str) -> Result<usize, String> {
        self.clear_if(profile, std::future::ready(Ok(()))).await
    }

    pub(crate) async fn clear_if(
        self: &Arc<Self>,
        profile: &str,
        may: impl Future<Output = Result<(), String>>,
    ) -> Result<usize, String> {
        let _guard = self.activate_lock.lock().await;
        may.await?;
        if self.profiles.get(profile)?.is_none() {
            return Err("that browser profile is gone".to_string());
        }
        let live = self.live_sessions_of(profile);
        for session in &live {
            self.sleep_inner(&session.id, "stopped").await;
        }
        self.close_browser(profile).await;
        self.recordings.forget_moments(profile).await?;
        let tabs = self.tabs_of(profile);
        for tab in &tabs {
            tab.forget_steps();
        }
        self.previews
            .clear_tabs(&tabs)
            .map_err(|e| format!("removing the tabs' pictures failed: {e}"))?;
        for tab in tabs {
            tab.remember(None);
        }
        if profile == DEFAULT_ID {
            for dir in [
                self.profile_dir(),
                self.downloads_dir(),
                self.uploads_dir_of(DEFAULT_ID),
                self.lightpanda_dir(),
                self.obscura_dir(),
            ] {
                remove_dir(&dir).await?;
            }
        } else {
            remove_dir(&self.own_dir(profile)).await?;
        }
        for tab in self.tabs_of(profile) {
            tab.downloads
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
        }
        Ok(live.len())
    }

    /// Remove a profile: close its tabs, then delete its data, then its name.
    /// When its data cannot be deleted the profile stays. Returns how many tabs
    /// were closed.
    pub async fn remove_profile(self: &Arc<Self>, profile: &str) -> Result<usize, String> {
        if profile == DEFAULT_ID {
            return Err(
                "the default browser profile cannot be removed; clear its data instead".to_string(),
            );
        }
        // Held to the end: a tab opened meanwhile waits, and then finds the
        // profile gone.
        let _guard = self.activate_lock.lock().await;
        let Some(entry) = self.profiles.get(profile)? else {
            return Err("that browser profile is gone".to_string());
        };
        if self.any_held_in(Some(profile)) {
            return Err(crate::holder::words::HELD_FOR_ALL.to_string());
        }
        let tabs = self.tabs_of(profile);
        for tab in &tabs {
            self.stop_inner(&tab.id, "stopped", false).await;
        }
        self.close_browser(profile).await;
        self.recordings.forget_moments(profile).await?;
        remove_dir(&self.own_dir(profile)).await.map_err(|e| {
            format!(
                "the data of browser profile \"{}\" could not be deleted, so the profile stays: \
                 {e}",
                entry.name
            )
        })?;
        self.profiles.forget(profile)?;
        Ok(tabs.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_chromium_has_other_profiles() {
        for engine in [BrowserEngine::Lightpanda, BrowserEngine::Obscura] {
            assert!(engine_check(DEFAULT_ID, engine).is_ok());
            let error = engine_check("a1", engine).unwrap_err();
            assert!(error.contains(engine.as_str()), "{error}");
        }
        assert!(engine_check("a1", BrowserEngine::Chromium).is_ok());
    }

    #[test]
    fn the_profile_used_longest_ago_sleeps_first_and_incognito_tabs_last() {
        let candidate = |profile: &str, last_used_ms, has_incognito| Candidate {
            has_incognito,
            last_used_ms,
            profile: profile.to_string(),
        };
        let all = [
            candidate("new", 9, false),
            candidate("private", 1, true),
            candidate("old", 5, false),
        ];
        assert_eq!(all.into_iter().min().unwrap().profile, "old");
    }

    #[tokio::test]
    async fn a_folder_that_is_not_there_counts_as_removed() {
        let dir = std::env::temp_dir().join(format!("browser-gone-{}", uuid::Uuid::new_v4()));
        assert_eq!(remove_dir(&dir).await, Ok(()));
        std::fs::create_dir_all(dir.join("chromium/Default")).unwrap();
        assert_eq!(remove_dir(&dir).await, Ok(()));
        assert!(!dir.exists());
    }
}
