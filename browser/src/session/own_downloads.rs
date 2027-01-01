//! What is downloaded out of the worker's own folder does not stay. Chromium
//! tells of a download where it began and to whoever listens to the whole
//! browser, and a window that a page opened is no tab. So each Chromium is
//! listened to as a whole, from its launch on.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chromiumoxide::cdp::browser_protocol::browser as cdp_browser;
use chromiumoxide::error::CdpError;
use futures::StreamExt;

use super::{Backing, Sessions, SharedBrowser};
use crate::config::BrowserEngine;
use crate::profiles::DEFAULT_ID;

/// Where a download may not stay. What a tab of the profile downloaded may be
/// downloaded in the profile again, and nowhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refused {
    in_profile: bool,
    in_incognito: bool,
}

impl Refused {
    fn anywhere(self) -> bool {
        self.in_profile || self.in_incognito
    }
}

/// A browser's downloads that are not over. Their beginnings and their ends come
/// on streams of their own, in no order between them.
#[derive(Default)]
struct UnderWay {
    begun: HashMap<String, Refused>,
    /// Ended, and the beginning is still to come.
    ended: HashSet<String>,
}

impl UnderWay {
    /// Whether it goes on: false when its end was here first.
    fn begins(&mut self, guid: &str, refused: Refused) -> bool {
        let goes_on = !self.ended.remove(guid);
        if goes_on {
            self.begun.insert(guid.to_string(), refused);
        }
        goes_on
    }

    /// What its beginning said, when that was here first.
    fn ends(&mut self, guid: &str) -> Option<Refused> {
        let begun = self.begun.remove(guid);
        if begun.is_none() {
            self.ended.insert(guid.to_string());
        }
        begun
    }
}

/// When to look again for what a refused download left: cancelled just as it
/// ends, Chromium can put the file in its place after it said that it is over.
const LOOK_AGAIN: [Duration; 2] = [Duration::from_millis(500), Duration::from_secs(2)];

enum Told {
    Begins(Arc<cdp_browser::EventDownloadWillBegin>),
    Ends(String),
}

/// Take away what lies in `folder` of the download: the file, and what Chromium
/// calls it while it is written.
fn remove(folder: &Path, guid: &str) {
    if guid.contains(['/', '\\']) || guid.contains("..") {
        return;
    }
    for name in [guid.to_string(), format!("{guid}.crdownload")] {
        let _ = std::fs::remove_file(folder.join(name));
    }
}

impl Sessions {
    /// Listen to all downloads of a browser that was just launched, and keep none
    /// of the worker's own files. Fails when Chromium does not tell of them.
    pub(super) async fn watch_downloads(
        self: &Arc<Self>,
        shared: &Arc<SharedBrowser>,
    ) -> Result<(), String> {
        if shared.engine != BrowserEngine::Chromium {
            return Ok(());
        }
        let profile = shared.profile.clone();
        let named = (profile != DEFAULT_ID).then_some(profile.as_str());
        let folder = self.downloads_dir_of(named);
        // The same as every tab sets for its own.
        let behavior = cdp_browser::SetDownloadBehaviorParams::builder()
            .behavior(cdp_browser::SetDownloadBehaviorBehavior::AllowAndName)
            .download_path(folder.to_string_lossy().to_string())
            .events_enabled(true)
            .build()?;
        let failed = |e: CdpError| format!("the browser does not tell of its downloads: {e}");
        let (begins, goes_on) = {
            let browser = shared.browser.lock().await;
            let begins = browser
                .event_listener::<cdp_browser::EventDownloadWillBegin>()
                .await
                .map_err(failed)?;
            let goes_on = browser
                .event_listener::<cdp_browser::EventDownloadProgress>()
                .await
                .map_err(failed)?;
            browser.execute(behavior).await.map_err(failed)?;
            (begins, goes_on)
        };
        let ends = goes_on.filter_map(|event| {
            let over = event.state != cdp_browser::DownloadProgressState::InProgress;
            futures::future::ready(over.then(|| Told::Ends(event.guid.clone())))
        });
        let mut told = futures::stream::select(begins.map(Told::Begins), ends);
        let sessions = Arc::downgrade(self);
        let shared = Arc::downgrade(shared);
        // Ends with the browser's connection.
        tokio::spawn(async move {
            let mut under_way = UnderWay::default();
            while let Some(told) = told.next().await {
                let Some(sessions) = sessions.upgrade() else {
                    break;
                };
                match told {
                    Told::Begins(event) => {
                        let refused = Refused {
                            in_profile: sessions
                                .refuse_own_file(&event.url, Some(&profile))
                                .is_err(),
                            in_incognito: sessions.refuse_own_file(&event.url, None).is_err(),
                        };
                        let goes_on = under_way.begins(&event.guid, refused);
                        if !refused.anywhere() {
                            continue;
                        }
                        if goes_on && let Some(shared) = shared.upgrade() {
                            sessions.cancel_download(shared, &event.guid, refused);
                        }
                        sessions.remove_refused(&folder, &event.guid, refused);
                    }
                    // Cancelled or too late for that: what is there now is all
                    // there will be.
                    Told::Ends(guid) => {
                        if let Some(refused) = under_way.ends(&guid) {
                            sessions.remove_refused(&folder, &guid, refused);
                        }
                    }
                }
            }
            // The browser is gone, and with it the ends still to come.
            for (guid, refused) in under_way.begun {
                if refused.in_profile {
                    remove(&folder, &guid);
                }
            }
        });
        Ok(())
    }

    /// On a task of its own: whoever closes the browser holds it for a while, and
    /// what it tells must not wait for that.
    fn cancel_download(&self, shared: Arc<SharedBrowser>, guid: &str, refused: Refused) {
        // Chromium looks for a download in one context, and doesn't tell which one
        // it is in: the profile's has no name, each incognito tab has its own.
        let mut contexts = Vec::new();
        if refused.in_profile {
            contexts.push(None);
        }
        for session in self.live_sessions() {
            let here =
                matches!(&session.backing, Backing::Shared(its) if Arc::ptr_eq(its, &shared));
            if here && let Some(context) = &session.context {
                contexts.push(Some(context.id().clone()));
            }
        }
        let guid = guid.to_string();
        tokio::spawn(async move {
            let browser = shared.browser.lock().await;
            for context in contexts {
                let mut cancel = cdp_browser::CancelDownloadParams::new(guid.clone());
                cancel.browser_context_id = context;
                let _ = browser.execute(cancel).await;
            }
        });
    }

    fn remove_refused(self: &Arc<Self>, folder: &Path, guid: &str, refused: Refused) {
        self.remove_what_is_there(folder, guid, refused);
        let sessions = Arc::downgrade(self);
        let (folder, guid) = (folder.to_path_buf(), guid.to_string());
        tokio::spawn(async move {
            for wait in LOOK_AGAIN {
                tokio::time::sleep(wait).await;
                let Some(sessions) = sessions.upgrade() else {
                    break;
                };
                sessions.remove_what_is_there(&folder, &guid, refused);
            }
        });
    }

    fn remove_what_is_there(&self, folder: &Path, guid: &str, refused: Refused) {
        if refused.in_profile {
            remove(folder, guid);
        }
        if refused.in_incognito {
            let folders: Vec<PathBuf> = self
                .list_tabs()
                .into_iter()
                .filter(|tab| tab.incognito)
                .filter_map(|tab| tab.downloads_dir.clone())
                .collect();
            for folder in folders {
                remove(&folder, guid);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOWHERE: Refused = Refused {
        in_profile: true,
        in_incognito: true,
    };
    const ANYWHERE: Refused = Refused {
        in_profile: false,
        in_incognito: false,
    };

    #[test]
    fn a_download_is_known_whichever_of_its_two_ends_comes_first() {
        let mut under_way = UnderWay::default();
        assert!(under_way.begins("g-1", NOWHERE), "it goes on");
        assert_eq!(under_way.ends("g-1"), Some(NOWHERE));

        assert_eq!(under_way.ends("g-2"), None, "of what, is still to come");
        assert!(!under_way.begins("g-2", NOWHERE), "it is over");

        assert!(under_way.begins("g-3", ANYWHERE));
        assert!(under_way.begins("g-4", NOWHERE));
        assert_eq!(under_way.ends("g-3"), Some(ANYWHERE));
        assert_eq!(under_way.ends("g-4"), Some(NOWHERE));
        // Nothing is kept of what is over.
        assert!(under_way.begun.is_empty() && under_way.ended.is_empty());
    }

    #[test]
    fn only_the_download_itself_is_taken_away() {
        let folder =
            std::env::temp_dir().join(format!("browser-downloads-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(folder.join("downloads")).unwrap();
        let names = ["g-1", "g-1.crdownload", "g-10", "g-2", "g-2.crdownload"];
        for name in names {
            std::fs::write(folder.join("downloads").join(name), "made up").unwrap();
        }
        std::fs::write(folder.join("beside"), "made up").unwrap();
        for guid in ["g-1", "../beside", "..", "nobody's"] {
            remove(&folder.join("downloads"), guid);
        }
        let mut left: Vec<String> = std::fs::read_dir(folder.join("downloads"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(left, ["g-10", "g-2", "g-2.crdownload"]);
        assert!(folder.join("beside").exists());
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
