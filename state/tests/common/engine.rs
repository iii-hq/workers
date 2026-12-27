#![allow(dead_code)]
//! Connect-or-skip wrapper around the iii SDK.
//!
//! These are e2e tests: they only make sense with a running engine, and they
//! write to it (scopes, private namespaces, configuration entries). So they
//! run only against the engine `III_ENGINE_WS_URL` names: there is no default.
//! Without it, `get_or_init`/`connect_fresh` return `None` and the caller
//! skips the test, connecting nowhere; this keeps CI (which runs with no
//! engine) and casual local runs green. Set `III_E2E_REQUIRE` to any value to
//! fail loudly instead, on no URL or an unreachable engine.
//!
//! A URL on port 49134 is refused unless `III_E2E_ALLOW_DEFAULT_PORT=1`:
//! 49134 is the default port of people's own engines, the one their apps and
//! agents run on, and a test run there writes into it.
//!
//! One engine connection per test binary process via `OnceCell` — the
//! WebSocket handshake dwarfs per-test overhead.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{CallRequest, IIIClient, InitOptions, register_worker};
use serde_json::json;
use tokio::sync::OnceCell;

/// The default port of an iii engine: people's own, never a test's unless asked.
const DEFAULT_ENGINE_PORT: u16 = 49134;

static ENGINE: OnceCell<Option<Arc<IIIClient>>> = OnceCell::const_new();

fn required() -> bool {
    std::env::var_os("III_E2E_REQUIRE").is_some()
}

/// The engine the e2e tests may write to: `III_ENGINE_WS_URL`, and nothing
/// else. `None` when it is not set, after saying so (a skip) or failing
/// under `III_E2E_REQUIRE`. A URL on the default port panics unless
/// `III_E2E_ALLOW_DEFAULT_PORT=1`, whatever else is set.
pub fn ws_url() -> Option<String> {
    let url = std::env::var("III_ENGINE_WS_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty());
    let Some(url) = url else {
        if required() {
            panic!(
                "III_E2E_REQUIRE is set but III_ENGINE_WS_URL is not: the e2e tests write to \
                 the engine they run on, so they need one named for them \
                 (e.g. ws://127.0.0.1:49970 of an engine started for the tests)"
            );
        }
        eprintln!(
            "[skip] III_ENGINE_WS_URL is not set: the e2e tests connect to no engine unless one \
             is named for them (set III_E2E_REQUIRE=1 to fail instead)"
        );
        return None;
    };
    if port_of(&url) == Some(DEFAULT_ENGINE_PORT)
        && std::env::var("III_E2E_ALLOW_DEFAULT_PORT").as_deref() != Ok("1")
    {
        panic!(
            "III_ENGINE_WS_URL is {url}, on port {DEFAULT_ENGINE_PORT}: the default port of \
             people's own engines, which these tests would write into. Run them against an \
             engine started for them on another port, or set III_E2E_ALLOW_DEFAULT_PORT=1 if \
             this engine really is a throwaway one."
        );
    }
    Some(url)
}

/// The port a `ws://` or `wss://` URL names (none for the scheme's default).
fn port_of(url: &str) -> Option<u16> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    // `[::1]:49134`: the port comes after the bracket.
    let after_host = match host_port.rfind(']') {
        Some(end) => &host_port[end + 1..],
        None => host_port,
    };
    after_host.rsplit_once(':')?.1.parse().ok()
}

/// Turn a failed connection attempt into either a panic (when
/// `III_E2E_REQUIRE` is set — an intentional e2e run that must fail loudly
/// on a missing engine) or a skip (the default — logs and returns `None` so
/// the caller can bail out of the test without failing it).
fn require_or_skip(url: &str, connected: Option<Arc<IIIClient>>) -> Option<Arc<IIIClient>> {
    if connected.is_some() {
        return connected;
    }

    if required() {
        panic!("e2e requires a running iii engine at {url} (III_ENGINE_WS_URL)");
    }

    eprintln!(
        "[skip] no iii engine reachable at {url} — skipping e2e test (set III_E2E_REQUIRE=1 to \
         fail instead)"
    );
    None
}

async fn try_connect_raw(url: &str) -> Option<Arc<IIIClient>> {
    try_connect_with(url, InitOptions::default()).await
}

async fn try_connect_with(url: &str, options: InitOptions) -> Option<Arc<IIIClient>> {
    let iii = Arc::new(register_worker(url, options));

    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        let probe = iii
            .call(CallRequest {
                function_id: "engine::workers::list".to_string(),
                payload: json!({}),
                action: None,
                timeout_ms: Some(800),
            })
            .await;
        match probe {
            Ok(_) => return Some(iii),
            Err(Error::NotConnected) => continue,
            Err(_) => continue,
        }
    }

    iii.shutdown_async().await;
    None
}

/// Open a fresh, dedicated engine connection (NOT the shared `OnceCell` one).
///
/// Needed when a test registers a function id that another test in the same
/// binary also registers (e.g. the state worker's fixed `state::*` function
/// ids, re-registered on every `boot::start` call): registering the same id
/// twice on one client panics, so such a test needs its own client. Returns
/// `None` (the caller should skip the test) if no engine is reachable, unless
/// `III_E2E_REQUIRE` is set, in which case it panics. The caller should
/// `shutdown_async()` the returned client when done.
///
/// Each connection has its own worker name. The engine refuses a second live
/// worker under one name, and may still see the previous test's for a moment
/// after its shutdown.
pub async fn connect_fresh() -> Option<Arc<IIIClient>> {
    connect_fresh_named(&format!("state-e2e-{}", uuid::Uuid::new_v4())).await
}

/// Like [`connect_fresh`], but registered under an explicit worker NAME —
/// for flows authorized by caller identity (`state::claim-namespace` grants
/// only the namespace matching the caller's own worker name).
pub async fn connect_fresh_named(name: &str) -> Option<Arc<IIIClient>> {
    let url = ws_url()?;
    let connected = try_connect_with(
        &url,
        InitOptions {
            metadata: Some(WorkerMetadata {
                name: name.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;
    require_or_skip(&url, connected)
}

/// Get-or-init the shared engine handle for this test binary.
///
/// Returns `None` (the caller should skip the test) if no engine is
/// reachable, unless `III_E2E_REQUIRE` is set, in which case it panics.
pub async fn get_or_init() -> Option<Arc<IIIClient>> {
    ENGINE
        .get_or_init(|| async {
            let url = ws_url()?;
            let connected = try_connect_raw(&url).await;
            require_or_skip(&url, connected)
        })
        .await
        .clone()
}

#[cfg(test)]
mod tests {
    use super::port_of;

    #[test]
    fn the_port_of_a_url() {
        assert_eq!(port_of("ws://127.0.0.1:49134"), Some(49134));
        assert_eq!(port_of("ws://localhost:49134/"), Some(49134));
        assert_eq!(port_of("wss://user:pw@host:49134/path?q=1"), Some(49134));
        assert_eq!(port_of("ws://[::1]:49134"), Some(49134));
        assert_eq!(port_of("ws://127.0.0.1:49970"), Some(49970));
        assert_eq!(port_of("ws://[::1]"), None);
        assert_eq!(port_of("ws://engine.example"), None);
    }
}
