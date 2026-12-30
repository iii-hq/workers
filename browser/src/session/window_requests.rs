//! A window starts on the page the site asked for. Hold it until Chromium asks
//! about local requests, and answer those for as long as the window is open: by
//! the rules of the tab that opened it, and by its own once it is a tab.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Session, Sessions, SharedBrowser, own_browsers};
use crate::config::BrowserEngine;
use crate::scrapling::cdp::{CdpClient, CdpSession};

const ANSWER: Duration = Duration::from_secs(10);

/// The pages that were let go. One that is closed while it is still held can
/// leave the page that opened it standing still.
#[derive(Default)]
pub(super) struct LetGo(tokio::sync::watch::Sender<HashSet<String>>);

impl LetGo {
    fn note(&self, target: String) {
        self.0.send_if_modified(|pages| pages.insert(target));
    }

    fn forget(&self, target: &str) {
        self.0.send_if_modified(|pages| pages.remove(target));
    }

    /// Until this page was let go, or that takes too long.
    pub(super) async fn until(&self, target: &str) {
        let mut pages = self.0.subscribe();
        let is_there = pages.wait_for(|pages| pages.contains(target));
        drop(tokio::time::timeout(ANSWER, is_there).await);
    }
}

async fn arm(page: &CdpSession) -> bool {
    let mut patterns = vec![json!({ "urlPattern": "file:*" })];
    patterns.extend(
        own_browsers::THIS_MACHINE
            .map(|url| json!({ "urlPattern": url, "resourceType": "Document" })),
    );
    let Ok(enabled) = page.send("Fetch.enable", json!({ "patterns": patterns })) else {
        return false;
    };
    matches!(tokio::time::timeout(ANSWER, enabled).await, Ok(Ok(_)))
}

impl Sessions {
    pub(super) async fn guard_windows(
        self: &Arc<Self>,
        shared: &Arc<SharedBrowser>,
    ) -> Result<(), String> {
        if shared.engine != BrowserEngine::Chromium {
            return Ok(());
        }
        // Separate from chromiumoxide: its page is handed over only after
        // the site has answered. No tab is opened before this is ready.
        let client = CdpClient::connect_websocket_url(&shared.websocket_address().await)
            .await
            .map_err(|_| "could not listen for new browser windows")?;
        let mut events = client.subscribe_any();
        let options = json!({
            "autoAttach": true,
            "waitForDebuggerOnStart": true,
            "flatten": true,
            "filter": [{"type":"page"}]
        });
        let attach = client
            .send("Target.setAutoAttach", options)
            .map_err(|e| e.to_string())?;
        tokio::time::timeout(ANSWER, attach)
            .await
            .map_err(|_| "Chromium did not answer about new windows")?
            .map_err(|e| e.to_string())?;
        let (sessions, browser) = (Arc::downgrade(self), Arc::downgrade(shared));
        tokio::spawn(async move {
            // By the connection to it: a page, and the one that opened it.
            let mut pages = HashMap::<String, (String, Option<String>)>::new();
            while let Ok(event) = events.recv().await {
                let (Some(sessions), Some(shared)) = (sessions.upgrade(), browser.upgrade()) else {
                    return;
                };
                let p = &event.params;
                match event.method.as_str() {
                    "Target.attachedToTarget" if p["waitingForDebugger"] == true => {
                        let info = &p["targetInfo"];
                        let ids = (p["sessionId"].as_str(), info["targetId"].as_str());
                        let (Some(id), Some(target)) = ids else {
                            continue;
                        };
                        let target = target.to_string();
                        let opener = info["openerId"].as_str().map(str::to_string);
                        pages.insert(id.to_string(), (target.clone(), opener));
                        let page = client.session(id);
                        let client = client.clone();
                        let shared = shared.clone();
                        tokio::spawn(async move {
                            if arm(&page).await {
                                let go = page.send("Runtime.runIfWaitingForDebugger", json!({}));
                                if let Ok(gone_on) = go
                                    && let Ok(Ok(_)) = tokio::time::timeout(ANSWER, gone_on).await
                                {
                                    shared.let_go.note(target);
                                }
                            } else {
                                let close = json!({"targetId": target});
                                drop(client.send("Target.closeTarget", close));
                            }
                        });
                    }
                    "Target.detachedFromTarget" => {
                        if let Some(id) = p["sessionId"].as_str()
                            && let Some((target, _)) = pages.remove(id)
                        {
                            shared.let_go.forget(&target);
                        }
                    }
                    "Fetch.requestPaused" => {
                        let Some(id) = event.session_id else { continue };
                        let (own, opener) = match pages.get(&id) {
                            Some((target, opener)) => (
                                sessions.session_of(target),
                                opener.as_ref().and_then(|t| sessions.session_of(t)),
                            ),
                            None => (None, None),
                        };
                        let opener = opener.filter(|s| {
                            s.shared_browser().is_some_and(|b| Arc::ptr_eq(&b, &shared))
                        });
                        let page = client.session(id);
                        answer(&sessions, &page, p, own.as_deref(), opener.as_deref());
                    }
                    _ => {}
                }
            }
            if let (Some(sessions), Some(shared)) = (sessions.upgrade(), browser.upgrade()) {
                sessions.on_browser_lost(&shared).await;
            }
        });
        Ok(())
    }
}

fn answer(
    sessions: &Sessions,
    page: &CdpSession,
    params: &Value,
    own: Option<&Session>,
    opener: Option<&Session>,
) {
    let id = &params["requestId"];
    let refused = match params["request"]["url"].as_str() {
        Some(url) => {
            let file = match own {
                Some(tab) => sessions.refuse_own_file_in(&tab.tab, url),
                None => {
                    let profile = opener.filter(|s| s.tab.persists());
                    sessions.refuse_own_file(url, profile.map(|s| s.tab.profile_id()))
                }
            };
            file.and_then(|()| sessions.refuse_control_page(url)).err()
        }
        None => Some("a request without an address".to_string()),
    };
    let Some(why) = refused else {
        drop(page.send("Fetch.continueRequest", json!({"requestId": id})));
        return;
    };
    // The tab's own gate may not hear of a request that ends here.
    if let Some(tab) = own
        && params["resourceType"] == "Document"
        && params["frameId"]
            .as_str()
            .is_some_and(|f| tab.has_target(f))
    {
        tab.record_navigation_error(why);
    }
    let failed = json!({"requestId": id, "errorReason": "BlockedByClient"});
    drop(page.send("Fetch.failRequest", failed));
}
