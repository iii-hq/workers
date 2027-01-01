//! None attaches to the worker's own browser: a tab in it is opened with
//! `browser::sessions::start`. Where a caller may name a browser by its address
//! (`browser::sessions::attach`, `browser::tabs::list`, the scraping functions'
//! `cdp_url`), it is told by what it says of itself, since many addresses lead
//! to one browser: by the id in its `webSocketDebuggerUrl`, and by the ids of its
//! pages, which no other browser has.
//!
//! No tab opens the control page of the worker's own browser either, which
//! answers on this machine at the port it listens on.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};

use chromiumoxide::Browser;
use chromiumoxide::cdp::browser_protocol::target::GetTargetsParams;

use super::{Sessions, SharedBrowser};

/// The id in a debugger address, of a browser or of one of its pages:
/// `ws://host/devtools/browser/<id>`.
fn id_in(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    let id = url.path().strip_prefix("/devtools/")?.split('/').nth(1)?;
    (!id.is_empty()).then(|| id.to_string())
}

/// The documents Chromium asks about before a tab opens them, for the control
/// page: every address of this machine that Chromium answers to, and one with a
/// user in it, which hides the host from a pattern.
pub(super) const THIS_MACHINE: [&str; 6] = [
    "http://127.*",
    "http://0.0.0.0*",
    "http://[*",
    "http://localhost*",
    "http://*.localhost*",
    "http://*@*",
];

/// The port of an address on this machine; None for any other.
fn port_here(url: &str) -> Option<u16> {
    use std::net::Ipv4Addr;
    let here = |ip: Ipv4Addr| ip.is_loopback() || ip.is_unspecified();
    let url = url::Url::parse(url).ok()?;
    let is_here = match url.host()? {
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        url::Host::Ipv4(ip) => here(ip),
        url::Host::Ipv6(ip) => {
            ip.is_loopback() || ip.is_unspecified() || ip.to_ipv4_mapped().is_some_and(here)
        }
    };
    if !is_here {
        return None;
    }
    url.port_or_known_default()
}

/// The ports the worker's own browsers listen on. Beside their slots, which are
/// locked while one starts or ends, and a page must not wait for that.
#[derive(Default)]
pub(super) struct Ports(Mutex<Vec<(u16, Weak<SharedBrowser>)>>);

impl Ports {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(u16, Weak<SharedBrowser>)>> {
        let mut ports = self.0.lock().unwrap_or_else(|p| p.into_inner());
        // Once its browser is gone, a port may be anybody's.
        ports.retain(|(_, browser)| {
            browser.upgrade().is_some_and(|shared| {
                let renders = shared.renders.lock().unwrap_or_else(|p| p.into_inner());
                !renders.exited
            })
        });
        ports
    }
}

/// The ids of a browser's pages and workers.
pub(super) async fn targets_of(browser: &Browser) -> Result<Vec<String>, String> {
    let targets = browser
        .execute(GetTargetsParams::default())
        .await
        .map_err(|e| format!("the browser does not say which pages it has: {e}"))?;
    Ok(targets
        .result
        .target_infos
        .iter()
        .map(|target| target.target_id.inner().clone())
        .collect())
}

fn refusal() -> String {
    "none attaches to the worker's own browser; open a tab in it with browser::sessions::start"
        .to_string()
}

impl Sessions {
    /// Keep in mind where a browser that was just launched listens.
    pub(super) async fn note_port(&self, shared: &Arc<SharedBrowser>) {
        if let Some(port) = port_here(&shared.websocket_address().await) {
            self.own_ports.lock().push((port, Arc::downgrade(shared)));
        }
    }

    /// Refuse the control page of a browser this worker runs.
    pub fn refuse_control_page(&self, url: &str) -> Result<(), String> {
        let Some(asked) = port_here(url) else {
            return Ok(());
        };
        if self.own_ports.lock().iter().any(|(port, _)| *port == asked) {
            return Err("no tab opens the control page of the worker's own browser".to_string());
        }
        Ok(())
    }

    /// The ids by which the browsers this worker runs now are told from others.
    async fn own_ids(&self) -> Result<HashSet<String>, String> {
        let mut ids = HashSet::new();
        for shared in self.running_browsers().await {
            ids.extend(id_in(&shared.websocket_address().await));
            let browser = shared.browser.lock().await;
            ids.extend(targets_of(&browser).await?);
        }
        Ok(ids)
    }

    /// Refuse an address that names one of them. Before anything is sent there,
    /// and again for the address an http endpoint answers with.
    pub(super) async fn refuse_own_address(&self, url: &str) -> Result<(), String> {
        let Some(id) = id_in(url) else {
            return Ok(());
        };
        if self.own_ids().await?.contains(&id) {
            return Err(refusal());
        }
        Ok(())
    }

    /// Refuse a browser that was connected to and has one of their pages,
    /// whatever its address. `theirs` asks it, only when there is need to; one
    /// that does not answer is refused as well.
    pub(super) async fn refuse_own_targets(
        &self,
        theirs: impl Future<Output = Result<Vec<String>, String>>,
    ) -> Result<(), String> {
        let own = self.own_ids().await?;
        if own.is_empty() || !theirs.await?.iter().any(|id| own.contains(id)) {
            return Ok(());
        }
        Err(refusal())
    }
}

/// The browsers this worker runs and the folder they run on, for code beside the
/// tabs that starts a browser or connects to one.
#[derive(Clone)]
pub struct OwnBrowsers(Option<Arc<Sessions>>);

impl std::fmt::Debug for OwnBrowsers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OwnBrowsers")
    }
}

impl OwnBrowsers {
    pub fn of(sessions: &Arc<Sessions>) -> Self {
        Self(Some(sessions.clone()))
    }

    /// For code that runs without any tabs, as a test does.
    pub fn none() -> Self {
        Self(None)
    }

    /// Refuse flags for a browser that lead into the worker's own folder.
    pub(crate) fn refuse_flags(&self, flags: &[String]) -> Result<(), String> {
        match &self.0 {
            Some(sessions) => sessions.refuse_own_flags(flags),
            None => Ok(()),
        }
    }

    pub(crate) async fn refuse_address(&self, url: &str) -> Result<(), String> {
        match &self.0 {
            Some(sessions) => sessions.refuse_own_address(url).await,
            None => Ok(()),
        }
    }

    pub(crate) async fn refuse_targets(
        &self,
        theirs: impl Future<Output = Result<Vec<String>, String>>,
    ) -> Result<(), String> {
        match &self.0 {
            Some(sessions) => sessions.refuse_own_targets(theirs).await,
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_browser_is_told_by_its_id_and_not_by_where_it_listens() {
        for url in [
            "ws://127.0.0.1:9222/devtools/browser/abc-1",
            "ws://[::1]:4711/devtools/browser/abc-1",
            "wss://relay.test/devtools/browser/abc-1?token=x",
            "ws://127.0.0.1:9222/devtools/page/abc-1",
        ] {
            assert_eq!(id_in(url).as_deref(), Some("abc-1"), "{url}");
        }
        for url in [
            "http://127.0.0.1:9222",
            "ws://127.0.0.1:9222/",
            "ws://127.0.0.1:9222/devtools/browser",
            "ws://127.0.0.1:9222/devtools/browser/",
            "nothing",
        ] {
            assert_eq!(id_in(url), None, "{url}");
        }
    }

    #[test]
    fn this_machine_has_many_names() {
        for host in [
            "127.0.0.1",
            "127.1",
            "2130706433",
            "127.9.9.9",
            "0.0.0.0",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "localhost",
            "LOCALHOST.",
            "a.b.localhost",
            "user:secret@127.0.0.1",
        ] {
            let url = format!("http://{host}:9222/json/list");
            assert_eq!(port_here(&url), Some(9222), "{url}");
        }
        for url in [
            "http://10.0.0.1:9222/",
            "http://notlocalhost:9222/",
            "http://localhost.test:9222/",
            "file:///tmp/a",
            "about:blank",
        ] {
            assert_eq!(port_here(url), None, "{url}");
        }
    }
}
