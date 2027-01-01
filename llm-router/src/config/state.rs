//! Hot-swappable, in-memory snapshot of the complete `llm-router`
//! configuration entry.
//!
//! Request handlers clone the inner `Arc` under a short read lock, so they
//! never hold the lock while doing async work. Configuration changes replace
//! the whole snapshot after re-fetching the authoritative stored value.
use std::collections::BTreeSet;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::provider_scaffold::cache::RESOLVE_TTL;
use crate::provider_scaffold::http::{is_relay, relay_problem};
use crate::provider_scaffold::router_client::CALL_TIMEOUT;
use crate::settings::{RouterSettings, parse_settings};

/// How long a provider may keep calling the `api_url` it had before an edit:
/// a resolve in flight at the edit can arrive as late as its timeout, and is
/// cached from then on.
const REPLACED_URL_TTL: Duration = RESOLVE_TTL.saturating_add(CALL_TIMEOUT);

/// An `api_url` a provider's slice held before an edit; `None` for none.
#[derive(Debug, Clone, PartialEq)]
struct ReplacedUrl {
    provider: String,
    api_url: Option<String>,
    /// `relay_urls` lists it, or has an entry that could mean it, before the
    /// edit or after.
    relay: bool,
    at: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ConfigSnapshot {
    revision: u64,
    value: Value,
    settings: RouterSettings,
    replaced_urls: Vec<ReplacedUrl>,
}

impl ConfigSnapshot {
    pub fn from_value(value: Value) -> Self {
        let settings = parse_settings(&value);
        let snapshot = Self {
            revision: 0,
            value,
            settings,
            replaced_urls: Vec::new(),
        };
        for provider in snapshot.provider_ids() {
            if let Some(problem) = snapshot.relay_problem(provider) {
                tracing::warn!(%provider, %problem, "invalid setting; the provider is not local until it is right");
            }
        }
        snapshot
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn settings(&self) -> &RouterSettings {
        &self.settings
    }

    pub fn provider_slice(&self, provider: &str) -> Option<&Value> {
        self.value
            .get("providers")
            .and_then(Value::as_object)
            .and_then(|providers| providers.get(provider))
            .filter(|slice| slice.is_object())
    }

    /// The `api_url` stored for `provider`.
    pub fn api_url(&self, provider: &str) -> Option<&str> {
        self.provider_slice(provider)?.get("api_url")?.as_str()
    }

    /// The addresses `provider`'s slice lists under `relay_urls`. What is not
    /// text, or not a list, is an entry in its JSON form, which is no address:
    /// [`relay_problem`] finds it.
    pub fn relay_urls(&self, provider: &str) -> Vec<String> {
        let listed = self
            .provider_slice(provider)
            .and_then(|slice| slice.get("relay_urls"));
        match listed {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(entries)) => entries
                .iter()
                .map(|entry| {
                    entry
                        .as_str()
                        .map_or_else(|| entry.to_string(), String::from)
                })
                .collect(),
            Some(other) => vec![other.to_string()],
        }
    }

    /// What is wrong with `provider`'s `relay_urls`; see [`relay_problem`].
    pub fn relay_problem(&self, provider: &str) -> Option<String> {
        relay_problem(&self.relay_urls(provider))
    }

    /// Whether `relay_urls` lists `api_url` for `provider`, or has an entry
    /// that could mean it.
    fn may_be_relay(&self, provider: &str, api_url: &str) -> bool {
        is_relay(api_url, &self.relay_urls(provider)) || self.relay_problem(provider).is_some()
    }

    /// The stored `api_url`s `provider` may still be calling after an edit, each
    /// with whether `relay_urls` lists it or has an entry that could mean it,
    /// before the edit or after.
    pub fn replaced_api_urls(&self, provider: &str) -> impl Iterator<Item = (Option<&str>, bool)> {
        self.replaced_urls
            .iter()
            .filter(move |old| old.provider == provider && old.at.elapsed() < REPLACED_URL_TTL)
            .map(|old| (old.api_url.as_deref(), old.relay))
    }

    fn provider_ids(&self) -> impl Iterator<Item = &String> {
        let providers = self.value.get("providers").and_then(Value::as_object);
        providers.into_iter().flat_map(|providers| providers.keys())
    }
}

impl Default for ConfigSnapshot {
    fn default() -> Self {
        Self::from_value(Value::Null)
    }
}

/// Live configuration shared by every router handler.
pub type ConfigCell = Arc<RwLock<Arc<ConfigSnapshot>>>;

pub fn new_config_cell(value: Value) -> ConfigCell {
    Arc::new(RwLock::new(Arc::new(ConfigSnapshot::from_value(value))))
}

pub fn snapshot(cell: &ConfigCell) -> Arc<ConfigSnapshot> {
    cell.read().unwrap().clone()
}

pub fn apply_config(cell: &ConfigCell, value: Value) {
    let mut current = cell.write().unwrap();
    if current.value == value {
        return;
    }
    let mut next = ConfigSnapshot::from_value(value);
    next.revision = current.revision.wrapping_add(1);
    next.settings.keep_valid(&current.settings);
    let at = Instant::now();
    let ids: BTreeSet<&String> = current.provider_ids().chain(next.provider_ids()).collect();
    let edited = ids
        .into_iter()
        .filter(|id| current.api_url(id) != next.api_url(id))
        .map(|id| ReplacedUrl {
            provider: id.clone(),
            api_url: current.api_url(id).map(String::from),
            relay: current
                .api_url(id)
                .is_some_and(|url| current.may_be_relay(id, url) || next.may_be_relay(id, url)),
            at,
        });
    next.replaced_urls = current
        .replaced_urls
        .iter()
        .filter(|old| old.at.elapsed() < REPLACED_URL_TTL)
        .cloned()
        .chain(edited)
        .collect();
    *current = Arc::new(next);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn swaps_the_full_entry_and_derived_settings_together() {
        let cell = new_config_cell(json!({
            "default_provider": "before",
            "providers": { "before": { "api_key": "old" } }
        }));
        let previous = snapshot(&cell);

        apply_config(
            &cell,
            json!({
                "default_provider": "after",
                "providers": { "after": { "api_key": "new" } }
            }),
        );

        let current = snapshot(&cell);
        assert_eq!(
            previous.settings().default_provider.as_deref(),
            Some("before")
        );
        assert_eq!(
            current.settings().default_provider.as_deref(),
            Some("after")
        );
        assert_eq!(
            current.provider_slice("after").unwrap()["api_key"],
            json!("new")
        );
        assert!(current.provider_slice("before").is_none());
    }
}
