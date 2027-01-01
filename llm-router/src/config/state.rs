//! Hot-swappable, in-memory snapshot of the complete `llm-router`
//! configuration entry.
//!
//! Request handlers clone the inner `Arc` under a short read lock, so they
//! never hold the lock while doing async work. Configuration changes replace
//! the whole snapshot after re-fetching the authoritative stored value, and
//! wake whoever subscribed to the cell.
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::watch;

use crate::provider_scaffold::cache::RESOLVE_TTL;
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
        Self {
            revision: 0,
            value,
            settings,
            replaced_urls: Vec::new(),
        }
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

    /// The stored `api_url`s `provider` may still be calling after an edit.
    pub fn replaced_api_urls(&self, provider: &str) -> impl Iterator<Item = Option<&str>> {
        self.replaced_urls
            .iter()
            .filter(move |old| old.provider == provider && old.at.elapsed() < REPLACED_URL_TTL)
            .map(|old| old.api_url.as_deref())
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
pub type ConfigCell = Arc<watch::Sender<Arc<ConfigSnapshot>>>;

pub fn new_config_cell(value: Value) -> ConfigCell {
    Arc::new(watch::Sender::new(Arc::new(ConfigSnapshot::from_value(
        value,
    ))))
}

pub fn snapshot(cell: &ConfigCell) -> Arc<ConfigSnapshot> {
    cell.borrow().clone()
}

pub fn apply_config(cell: &ConfigCell, value: Value) {
    cell.send_if_modified(|current| {
        let another = current.value != value;
        if another {
            *current = Arc::new(replacing(current, value));
        }
        another
    });
}

/// The snapshot of `value` that comes after `current`.
fn replacing(current: &ConfigSnapshot, value: Value) -> ConfigSnapshot {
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
            at,
        });
    next.replaced_urls = current
        .replaced_urls
        .iter()
        .filter(|old| old.at.elapsed() < REPLACED_URL_TTL)
        .cloned()
        .chain(edited)
        .collect();
    next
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

    #[test]
    fn only_another_value_wakes_who_waits_for_one() {
        let cell = new_config_cell(json!({ "default_provider": "before" }));
        let edited = cell.subscribe();
        apply_config(&cell, json!({ "default_provider": "before" }));
        assert!(!edited.has_changed().unwrap());
        apply_config(&cell, json!({ "default_provider": "after" }));
        assert!(edited.has_changed().unwrap());
    }
}
