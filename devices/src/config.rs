//! Config for the `devices` worker, held as a hot-swappable snapshot. A pool's
//! token is never in it, only the name it has in the `secrets` worker.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use arc_swap::ArcSwap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::leases::Limits;
use crate::pool::address;
use crate::secrets::reference;

pub type SharedConfig = Arc<ArcSwap<WorkerConfig>>;

/// A Simlock pool whose devices this server may lease.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PoolConfig {
    /// Lowercase letters, digits and `-`: part of every device's id.
    pub id: String,
    /// What the page calls it.
    #[serde(default)]
    pub name: String,
    /// The gateway's or worker's address: HTTPS, or this same machine.
    #[serde(default)]
    pub url: String,
    /// Where its agent token is: `secret://NAME`, a value in the `secrets`
    /// worker that `devices` may read. Never the token itself.
    #[serde(default)]
    pub token: String,
    /// Devices this server holds there at once. The pool has a limit of its own,
    /// `lease.maxPerRequester`, which is 1 unless it was raised.
    #[serde(default = "at_once")]
    #[schemars(range(min = 1, max = 20))]
    pub max_devices: u32,
    /// Minutes a device stays open at most; then it goes back.
    #[serde(default = "longest")]
    #[schemars(range(min = 5, max = 240))]
    pub max_minutes: u32,
}

fn at_once() -> u32 {
    1
}

fn longest() -> u32 {
    120
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct WorkerConfig {
    pub pools: Vec<PoolConfig>,
}

/// Where the worker notes which chat has which device, and which address each
/// token belongs to.
pub fn data_root() -> PathBuf {
    iii_worker_paths::resolve_path("data/devices")
}

impl PoolConfig {
    pub fn limits(&self) -> Limits {
        Limits {
            at_once: self.max_devices.clamp(1, 20) as usize,
            longest: Duration::from_secs(u64::from(self.max_minutes.clamp(5, 240)) * 60),
        }
    }

    /// Whether a device leased under `other` can still be reached with this.
    pub fn same_place(&self, other: &Self) -> bool {
        (&self.name, &self.url, &self.token) == (&other.name, &other.url, &other.token)
    }

    /// Why it can't be used, if so.
    fn check(&self) -> Result<(), String> {
        let id = &self.id;
        let fine = !id.is_empty()
            && id.len() <= 40
            && id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !fine {
            return Err("its id has to be lowercase letters, digits and '-' only".into());
        }
        address(&self.url)?;
        // Says nothing of what stands there: it may be the token.
        if reference(&self.token).is_none() {
            return Err(
                "its token belongs in the secrets worker; give the token's name here, \
                        such as secret://DEVICES_POOL_TOKEN"
                    .into(),
            );
        }
        Ok(())
    }
}

impl WorkerConfig {
    pub fn json_schema() -> serde_json::Value {
        let mut schema = serde_json::to_value(schemars::schema_for!(WorkerConfig))
            .expect("WorkerConfig schema serializes");
        schema["example"] = WorkerConfig::default().to_json();
        schema
    }

    /// Missing keys fall back to defaults; unknown keys are refused. A pool that
    /// can't be used is no reason to lose sight of the others: see
    /// [`Self::pools`].
    pub fn from_json(v: &serde_json::Value) -> Result<WorkerConfig, String> {
        serde_json::from_value(v.clone()).map_err(|e| format!("invalid devices config: {e}"))
    }

    /// Each pool, and why it can't be used, if so.
    pub fn pools(&self) -> Vec<(&PoolConfig, Result<(), String>)> {
        let mut ids = HashSet::new();
        self.pools
            .iter()
            .map(|pool| {
                let twice = !ids.insert(&pool.id);
                // A token belongs to one address. A pool that isn't filled in yet
                // has none, so it takes nothing from the others.
                let shared = || {
                    self.pools.iter().any(|other| {
                        reference(&other.token) == reference(&pool.token)
                            && other.url.trim_end_matches('/') != pool.url.trim_end_matches('/')
                            && other.check().is_ok()
                    })
                };
                let fine = if twice {
                    Err("another pool has the same id".to_string())
                } else {
                    pool.check().and_then(|()| {
                        if shared() {
                            Err("another pool has the same token at another address".to_string())
                        } else {
                            Ok(())
                        }
                    })
                };
                (pool, fine)
            })
            .collect()
    }

    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("WorkerConfig serializes")
    }

    pub fn into_shared(self) -> SharedConfig {
        Arc::new(ArcSwap::from_pointee(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn pool() -> Value {
        json!({
            "id": "mac-mini", "name": "Mac mini", "url": "https://simlock.example.com",
            "token": "secret://DEVICES_POOL_MAC_MINI"
        })
    }

    #[test]
    fn a_pool_needs_its_name_address_and_where_the_token_is() {
        let config = WorkerConfig::from_json(&json!({ "pools": [pool()] })).unwrap();
        let limits = config.pools[0].limits();
        assert_eq!((limits.at_once, limits.longest.as_secs()), (1, 7_200));
        assert_eq!(config.pools()[0].1, Ok(()));
        assert_eq!(WorkerConfig::from_json(&config.to_json()).unwrap(), config);
        assert!(WorkerConfig::default().pools.is_empty());
    }

    #[test]
    fn a_pool_that_would_not_work_or_not_be_safe_is_not_used_and_the_others_are() {
        for (key, value) in [
            ("id", "Mac mini"),
            ("id", ""),
            ("id", "a/b"),
            ("url", ""),
            ("url", "http://simlock.example.com"),
            ("token", ""),
            ("token", "slk_plain"),
            ("token", "env://DEVICES_POOL_TOKEN"),
            // The same id as the one before it.
            ("name", "Second"),
        ] {
            let mut bad = pool();
            bad[key] = value.into();
            let config = WorkerConfig::from_json(&json!({ "pools": [pool(), bad] })).unwrap();
            let pools = config.pools();
            assert_eq!(pools[0].1, Ok(()));
            let why = pools[1].1.clone().unwrap_err();
            assert!(!why.contains("slk_plain"), "{why}");
        }
        let mut other = pool();
        other["id"] = "other".into();
        other["token"] = "SECRET://DEVICES_POOL_MAC_MINI".into();
        other["url"] = "https://other.example.com".into();
        let config = WorkerConfig::from_json(&json!({ "pools": [other, pool()] })).unwrap();
        for (pool, fine) in config.pools() {
            assert!(fine.unwrap_err().contains("same token"), "{}", pool.id);
        }
        let mut typo = pool();
        typo["tokn"] = "x".into();
        assert!(WorkerConfig::from_json(&json!({ "pools": [typo] })).is_err());
    }
}
