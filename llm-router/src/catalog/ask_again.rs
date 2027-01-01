//! Asks every provider for its models again while the router runs. A provider
//! asks its vendor when it starts, when its key changes and when somebody
//! presses refresh; without this, a model or an effort level added meanwhile
//! showed only after one of those.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use futures::future::join_all;
use iii_sdk::{CallRequest, IIIClient};
use serde_json::json;

use crate::register::RouterRefs;
use crate::registry::refresh::Refresh;
use crate::registry::store::ProviderRecord;

/// How soon a provider is asked again that just lost all its models: a vendor's
/// front door may refuse one request (403) that has nothing to do with the key.
const SOON: Duration = Duration::from_secs(60);
/// How often in a row, before it waits for the next round as the others do.
const TRIES: u8 = 5;
/// One slow provider must not hold up the next round.
const TIMEOUT_MS: u64 = 60_000;

/// Whether `provider` has a list to ask for now.
fn asks(provider: &ProviderRecord) -> bool {
    provider.available && provider.declaration.supports_model_listing == Some(true)
}

/// The tries left for a provider that was just asked: `had` and `has` models
/// before and after, `left` as of the last try. `None` once there is nothing to
/// try again for.
fn tries(had: bool, has: bool, left: Option<u8>) -> Option<u8> {
    let left = if had { TRIES } else { left?.saturating_sub(1) };
    (!has && left > 0).then_some(left)
}

/// Keep the router's providers current for the life of the process.
pub fn spawn(iii: IIIClient, router: &RouterRefs) {
    let (registry, catalog, config) = (
        router.registry.clone(),
        router.catalog.clone(),
        router.config.clone(),
    );
    tokio::spawn(async move {
        // Its id, and whether it had models and has some now.
        let ask = |id: String| {
            let (catalog, iii) = (&catalog, &iii);
            async move {
                let had = !catalog.slice(&id).await.is_empty();
                let request = CallRequest {
                    function_id: Refresh::Models.function_id(&id),
                    // Nobody asked for it: a provider whose look at its models
                    // costs something leaves that part out (GitHub Copilot).
                    payload: json!({ "timed": true }),
                    action: None,
                    timeout_ms: Some(TIMEOUT_MS),
                };
                // One that cannot be reached keeps the list it has.
                if let Err(error) = iii.call(request).await {
                    tracing::debug!(provider = %id, %error, "the provider's models were not refreshed");
                }
                let has = !catalog.slice(&id).await.is_empty();
                (id, had, has)
            }
        };
        let mut edited = config.subscribe();
        let mut asked = Instant::now();
        let mut lost: HashMap<String, u8> = HashMap::new();
        loop {
            let every = edited.borrow_and_update().settings().models_refresh_s;
            let round = asked.checked_add(Duration::from_secs(every));
            let round = round.filter(|_| every > 0);
            let soon = (!lost.is_empty()).then(|| Instant::now() + SOON);
            let next = async {
                match round.into_iter().chain(soon).min() {
                    Some(at) => tokio::time::sleep_until(at.into()).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = next => {}
                // Another setting: look again how long to wait.
                _ = edited.changed() => continue,
            }
            let due = round.is_some_and(|at| Instant::now() >= at);
            let providers = registry.list().await.into_iter().filter(asks);
            let ids = providers.map(|provider| provider.declaration.id);
            let ids: Vec<String> = ids.filter(|id| due || lost.contains_key(id)).collect();
            if due {
                asked = Instant::now();
            }
            let answers = join_all(ids.into_iter().map(ask)).await;
            let again = answers.into_iter().filter_map(|(id, had, has)| {
                let left = tries(had, has, lost.get(&id).copied())?;
                Some((id, left))
            });
            lost = again.collect();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    // Prevents: a working provider without models for a quarter of an hour
    // because its vendor refused two requests in a row.
    #[test]
    fn a_provider_that_lost_its_models_is_asked_until_it_has_some() {
        assert_eq!(tries(true, true, None), None);
        assert_eq!(tries(false, false, None), None, "it never had any");
        let mut left = tries(true, false, None);
        assert_eq!(left, Some(TRIES));
        assert_eq!(tries(false, true, left), None);
        let mut rounds = 0;
        while left.is_some() {
            left = tries(false, false, left);
            rounds += 1;
        }
        assert_eq!(rounds, TRIES);
    }

    #[test]
    fn only_a_running_provider_with_a_list_is_asked() {
        let record = |available: bool, listing: Value| -> ProviderRecord {
            serde_json::from_value(json!({
                "declaration": { "id": "p", "supports_model_listing": listing },
                "token_hash": "", "worker_id": null, "available": available, "registered_at": 0,
            }))
            .unwrap()
        };
        assert!(asks(&record(true, json!(true))));
        assert!(!asks(&record(false, json!(true))));
        assert!(!asks(&record(true, json!(false))));
        assert!(!asks(&record(true, json!(null))));
    }
}
