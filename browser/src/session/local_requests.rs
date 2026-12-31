//! Files of this machine and its own addresses are asked about on the browser's
//! connection, not a page's: that one hears every request, of a frame with a
//! process of its own and of a window that is no tab yet too.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Sessions, SharedBrowser, own_browsers};
use crate::config::BrowserEngine;
use crate::scrapling::cdp::CdpClient;

const ANSWER: Duration = Duration::from_secs(10);

impl Sessions {
    /// Before the first tab opens, and for as long as the browser runs.
    pub(super) async fn guard_local_requests(
        self: &Arc<Self>,
        shared: &Arc<SharedBrowser>,
    ) -> Result<(), String> {
        if shared.engine != BrowserEngine::Chromium {
            return Ok(());
        }
        let client = CdpClient::connect_websocket_url(&shared.websocket_address().await)
            .await
            .map_err(|_| "could not listen for the browser's requests")?;
        let mut events = client.subscribe_any();
        let mut patterns = vec![json!({ "urlPattern": "file:*" })];
        patterns.extend(
            own_browsers::THIS_MACHINE
                .map(|url| json!({ "urlPattern": url, "resourceType": "Document" })),
        );
        let enabled = client
            .send("Fetch.enable", json!({ "patterns": patterns }))
            .map_err(|e| e.to_string())?;
        tokio::time::timeout(ANSWER, enabled)
            .await
            .map_err(|_| "Chromium did not answer about its requests")?
            .map_err(|e| e.to_string())?;
        let (sessions, browser) = (Arc::downgrade(self), Arc::downgrade(shared));
        tokio::spawn(async move {
            while let Ok(event) = events.recv().await {
                let (Some(sessions), Some(shared)) = (sessions.upgrade(), browser.upgrade()) else {
                    return;
                };
                if event.method != "Fetch.requestPaused" {
                    continue;
                }
                let client = client.clone();
                tokio::spawn(async move {
                    let request = &event.params;
                    let id = &request["requestId"];
                    let answer = match sessions.may_leave(&shared, request).await {
                        Ok(()) => client.send("Fetch.continueRequest", json!({ "requestId": id })),
                        Err(why) => {
                            sessions.tell_refused(request, why);
                            let failed =
                                json!({ "requestId": id, "errorReason": "BlockedByClient" });
                            client.send("Fetch.failRequest", failed)
                        }
                    };
                    drop(answer);
                });
            }
            // Nobody answers for this browser any more.
            if let (Some(sessions), Some(shared)) = (sessions.upgrade(), browser.upgrade()) {
                sessions.on_browser_lost(&shared).await;
            }
        });
        Ok(())
    }

    async fn may_leave(&self, shared: &Arc<SharedBrowser>, request: &Value) -> Result<(), String> {
        let url = request["request"]["url"].as_str();
        let url = url.ok_or("a request without an address")?;
        self.refuse_control_page(url)?;
        let Err(why) = self.refuse_own_file(url, None) else {
            return Ok(());
        };
        // What is left is a download, which opens in the tabs of its profile alone.
        self.refuse_own_file(url, Some(&shared.profile))?;
        let frame = request["frameId"].as_str().unwrap_or_default();
        match self.tab_going(frame).await {
            Some(tab) => self.refuse_own_file_in(&tab.tab, url),
            // In a tab, but Chromium does not say in which.
            None if self.has_private_tab(shared) => Err(why),
            None => Ok(()),
        }
    }

    fn has_private_tab(&self, shared: &Arc<SharedBrowser>) -> bool {
        self.live_sessions().iter().any(|session| {
            let browser = session.shared_browser();
            !session.tab.persists() && browser.is_some_and(|its| Arc::ptr_eq(&its, shared))
        })
    }

    /// The tab's own gate may not hear of a request that ends here.
    fn tell_refused(&self, request: &Value, why: String) {
        if request["resourceType"] == "Document"
            && let Some(page) = request["frameId"].as_str()
            && let Some(session) = self.session_of(page)
        {
            session.record_navigation_error(why);
        }
    }
}
