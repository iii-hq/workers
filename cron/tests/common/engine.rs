#![allow(dead_code)]
//! Connect-or-skip wrapper around the iii SDK.
//!
//! These are e2e tests: they boot the cron worker in-process on the engine
//! they are given, which reads and claims cron's scopes in that engine's
//! State. They connect only to `III_ENGINE_WS_URL`, never to a default, and
//! refuse port 49134 (where an engine listens unless told otherwise) unless
//! `III_E2E_ALLOW_DEFAULT_PORT=1`. Without an engine to use, or when it is
//! unreachable, `get_or_init`/`connect_fresh` return `None` and the caller
//! skips the test; set `III_E2E_REQUIRE` to any value to fail loudly instead.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::runtime::WorkerMetadata;
use iii_sdk::{
    CallRequest, IIIClient, InitOptions, ObserverHandle, RegisterFunction, Source, register_worker,
};
use serde_json::{Value, json};
use tokio::sync::OnceCell;

/// The port an engine listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 49134;

static ENGINE: OnceCell<Option<Arc<IIIClient>>> = OnceCell::const_new();

/// The engine the tests may use: `url` (`III_ENGINE_WS_URL`), and none
/// without it. One on the default port only with `allow_default_port`.
pub fn engine_url(url: Option<&str>, allow_default_port: bool) -> Result<String, String> {
    let Some(url) = url.map(str::trim).filter(|url| !url.is_empty()) else {
        return Err("III_ENGINE_WS_URL is not set".to_string());
    };
    if port_of(url) == Some(DEFAULT_PORT) && !allow_default_port {
        return Err(format!(
            "{url} is on port {DEFAULT_PORT}, the default engine's; \
             set III_E2E_ALLOW_DEFAULT_PORT=1 to test against it"
        ));
    }
    Ok(url.to_string())
}

/// The port of a `ws://host:port/...` URL, when it names one.
fn port_of(url: &str) -> Option<u16> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let (_, port) = authority.rsplit_once(':')?;
    port.parse().ok()
}

/// The engine from the environment, or why there is none.
pub fn ws_url() -> Result<String, String> {
    let url = std::env::var("III_ENGINE_WS_URL").ok();
    let allow = std::env::var("III_E2E_ALLOW_DEFAULT_PORT").is_ok_and(|v| v == "1");
    engine_url(url.as_deref(), allow)
}

fn skip_or_fail(why: &str) -> Option<Arc<IIIClient>> {
    if std::env::var("III_E2E_REQUIRE").is_ok() {
        panic!("e2e requires an iii engine: {why}");
    }
    eprintln!("[skip] {why} - skipping e2e test (set III_E2E_REQUIRE=1 to fail instead)");
    None
}

async fn connect(namespace: Option<&str>, name: Option<&str>) -> Option<Arc<IIIClient>> {
    let url = match ws_url() {
        Ok(url) => url,
        Err(why) => return skip_or_fail(&format!("no engine to test against: {why}")),
    };
    match try_connect_raw(&url, namespace, name).await {
        Some(iii) => Some(iii),
        None => skip_or_fail(&format!("no iii engine reachable at {url}")),
    }
}

async fn try_connect_raw(
    url: &str,
    namespace: Option<&str>,
    name: Option<&str>,
) -> Option<Arc<IIIClient>> {
    let iii = Arc::new(register_worker(
        url,
        InitOptions {
            namespace: namespace.map(str::to_owned),
            // The engine refuses a second live worker with the same name in a
            // namespace; the default name is per process.
            metadata: name.map(|name| WorkerMetadata {
                name: name.to_string(),
                ..WorkerMetadata::default()
            }),
            ..InitOptions::default()
        },
    ));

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

pub async fn connect_fresh() -> Option<Arc<IIIClient>> {
    connect(None, None).await
}

/// A fresh connection under its own worker name, for tests that connect
/// several clients from one process.
pub async fn connect_fresh_named(name: &str) -> Option<Arc<IIIClient>> {
    connect(None, Some(name)).await
}

pub async fn connect_fresh_in_namespace(namespace: &str) -> Option<Arc<IIIClient>> {
    connect(Some(namespace), None).await
}

pub async fn get_or_init() -> Option<Arc<IIIClient>> {
    ENGINE
        .get_or_init(|| async { connect(None, None).await })
        .await
        .clone()
}

/// Has `iii` observe `cron::on-tick` with `expression`, for a function of its own.
pub async fn observe(iii: &Arc<IIIClient>, target: &str, expression: &str) -> ObserverHandle {
    iii.register_function(
        target,
        RegisterFunction::new_async(|_: Value| async { Ok::<_, Error>(json!({})) }),
    );
    let handle = iii.observe(
        Source::function("cron::on-tick").args(json!({ "expression": expression })),
        target,
    );
    tokio::time::timeout(Duration::from_secs(10), handle.ready())
        .await
        .expect("observer neither became active nor failed within 10 s")
        .expect("the schedule is accepted");
    handle
}
