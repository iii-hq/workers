#![allow(dead_code)]
//! Connect-or-skip Redis adapter: unreachable Redis skips the test (CI and
//! redis-less boxes stay green); set `III_REDIS_REQUIRE` to any value to fail
//! loudly instead. Point at a server with `III_REDIS_URL` (default
//! `redis://localhost:6379`).

use std::sync::Arc;

use iii_state::adapters::{StateAdapter, build_adapter};
use iii_state::config::StateConfig;
use serde_json::json;

pub fn redis_url() -> String {
    std::env::var("III_REDIS_URL").unwrap_or_else(|_| "redis://localhost:6379".to_string())
}

pub async fn connect() -> Option<Arc<dyn StateAdapter>> {
    let url = redis_url();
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
