//! A window starts on the page the site asked for. Hold it until Chromium
//! asks about local requests, then hand over to the tab's own request gate.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Sessions, SharedBrowser, own_browsers};
use crate::config::BrowserEngine;
use crate::scrapling::cdp::{CdpClient, CdpSession};

const ANSWER: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Requests(Mutex<HashMap<String, CdpSession>>);

impl Requests {
    /// Called only once the normal gate is listening.
    pub(super) fn hand_over(&self, target: &str) {
        let page = self
            .0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(target);
        if let Some(page) = page {
            drop(page.send("Fetch.disable", json!({})));
        }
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
            let mut openers = HashMap::<String, String>::new();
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
                        if let Some(opener) = info["openerId"].as_str() {
                            openers.insert(id.to_string(), opener.to_string());
                        }
                        let page = client.session(id);
                        let target = target.to_string();
                        shared
                            .requests
                            .0
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .insert(target.clone(), page.clone());
                        let client = client.clone();
                        tokio::spawn(async move {
                            if arm(&page).await {
                                drop(page.send("Runtime.runIfWaitingForDebugger", json!({})));
                            } else {
                                let close = json!({"targetId": target});
                                drop(client.send("Target.closeTarget", close));
                            }
                        });
                    }
                    "Target.detachedFromTarget" => {
                        if let Some(id) = p["sessionId"].as_str() {
                            openers.remove(id);
                            shared
                                .requests
                                .0
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .retain(|_, page| page.id() != id);
                        }
                    }
                    "Fetch.requestPaused" => {
                        let Some(id) = event.session_id else { continue };
                        let opener = openers.get(&id).and_then(|t| sessions.session_of(t));
                        let profile = opener
                            .as_ref()
                            .filter(|s| s.tab.persists())
                            .filter(|s| {
                                s.shared_browser().is_some_and(|b| Arc::ptr_eq(&b, &shared))
                            })
                            .map(|s| s.tab.profile_id());
                        let page = client.session(id);
                        answer(&sessions, &page, p, profile);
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

fn answer(sessions: &Sessions, page: &CdpSession, params: &Value, profile: Option<&str>) {
    let id = &params["requestId"];
    let allowed = params["request"]["url"].as_str().is_some_and(|url| {
        sessions.refuse_own_file(url, profile).is_ok() && sessions.refuse_control_page(url).is_ok()
    });
    if allowed {
        drop(page.send("Fetch.continueRequest", json!({"requestId": id})));
    } else {
        let failed = json!({"requestId": id, "errorReason": "BlockedByClient"});
        drop(page.send("Fetch.failRequest", failed));
    }
}
