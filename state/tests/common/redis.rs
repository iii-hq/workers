#![allow(dead_code)]
//! Connect-or-skip Redis adapter: unreachable Redis skips the test (CI and
//! redis-less boxes stay green); set `III_REDIS_REQUIRE` to any value to fail
//! loudly instead. The tests write keys and ACL users to the server, so they
//! use only the one `III_REDIS_URL` names: there is no default, and without it
//! they skip (or fail under `III_REDIS_REQUIRE`) without connecting.

use std::sync::Arc;

use iii_state::adapters::{StateAdapter, build_adapter};
use iii_state::config::StateConfig;
use serde_json::json;

fn configured_url() -> Option<String> {
    std::env::var("III_REDIS_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
}

/// The server [`connect`] reached; only for a test that got an adapter from it.
pub fn redis_url() -> String {
    configured_url().expect("III_REDIS_URL names the server connect() reached")
}

pub async fn connect() -> Option<Arc<dyn StateAdapter>> {
    let Some(url) = configured_url() else {
        if std::env::var("III_REDIS_REQUIRE").is_ok() {
            panic!(
                "III_REDIS_REQUIRE is set but III_REDIS_URL is not: the tests write to the \
                 server they run on, so they need one named for them"
            );
        }
        eprintln!(
            "[skip] III_REDIS_URL is not set: the Redis tests connect to no server unless one \
             is named for them (set III_REDIS_REQUIRE=1 to fail instead)"
        );
        return None;
    };
    let config: StateConfig = serde_json::from_value(json!({
        "adapter": {"name": "redis", "config": {"redis_url": url}},
    }))
    .expect("redis state config");
    match build_adapter(&config).await {
        Ok(adapter) => Some(adapter),
        Err(error) => {
            if std::env::var("III_REDIS_REQUIRE").is_ok() {
                panic!("III_REDIS_REQUIRE is set but Redis is unreachable at {url}: {error}");
            }
            eprintln!(
                "[skip] no Redis reachable at {url} — skipping (set III_REDIS_REQUIRE=1 to fail \
                 instead)"
            );
            None
        }
    }
}
