//! The key a route's node signs in with when the route names a `tag` instead of an `auth_key`.
//!
//! The worker has the admin API make one as the node signs in: for one device, preauthorized,
//! carrying exactly the route's tag, valid for [`VALID`]. It reaches the node as a key a person
//! stored does, and nothing else: never the settings, `secrets`, an answer, an event or the log.
//! A key the node was refused with, or whose tags or kind are not those asked for, is deleted.
//! One that may still be in use, or that was lost on the way, expires by itself.

use std::time::Duration;

use serde_json::json;

use super::{Egress, KEY_AGAIN, SIGN_IN_AGAIN};
use crate::functions::keys::{self, Key, KeyValue};

/// How long a key can be used: its node signs in with it at once.
const VALID: Duration = Duration::from_secs(10 * 60);

/// The longest a pass waits for a credential or a key, so a slow answer does not keep it from the
/// other routes until their gates close ([`super::gate::lease`]).
const WITHIN: Duration = Duration::from_secs(15);

/// Ends the error of a request that may have made a key.
const UNSURE: &str = "if a key was made, nothing holds its value and it expires within ten minutes";

/// A key made for one sign-in.
pub(super) struct NodeKey {
    key: Key,
    pub(super) value: KeyValue,
}

impl NodeKey {
    pub(super) fn id(&self) -> &str {
        &self.key.id
    }

    /// Whether the key has the tag alone and works for one lasting device without approval. What
    /// the API does not say of these counts against it.
    pub(super) fn check(&self, tag: &str) -> Result<(), String> {
        let key = &self.key;
        if key.tags == [tag]
            && key.reusable == Some(false)
            && key.ephemeral == Some(false)
            && key.preauthorized == Some(true)
        {
            return Ok(());
        }
        Err(format!(
            "Tailscale made a key other than the one asked for (one device, preauthorized, only {tag}), so it was not used"
        ))
    }
}

/// The `what` that `call` answers; `late` ends the error of giving up on it after [`WITHIN`].
async fn within<T>(
    what: &str,
    late: &str,
    call: impl Future<Output = Result<T, String>>,
) -> Result<T, String> {
    let answer = tokio::time::timeout(WITHIN, call).await;
    answer.unwrap_or_else(|_| {
        Err(format!(
            "unavailable: no {what} within {} s; {late}",
            WITHIN.as_secs()
        ))
    })
}

impl Egress {
    /// Whether the worker has a credential to make keys with.
    pub(super) async fn can_make_keys(&self) -> Result<(), String> {
        within("credential", "no key was asked for", self.api.credential()).await
    }

    /// Makes a key for one sign-in of the route's node. An error means there is no key to use.
    /// `again` is how long to wait before the next try: [`KEY_AGAIN`], unless it is certain that
    /// no key was made.
    pub(super) async fn make_key(
        &self,
        route: &str,
        tag: &str,
        again: &mut Duration,
    ) -> Result<NodeKey, String> {
        *again = KEY_AGAIN;
        let body = json!({
            "keyType": "auth",
            // Shown in the admin console, which takes 50 characters.
            "description": format!("iii egress route {route}"),
            "expirySeconds": VALID.as_secs(),
            "capabilities": { "devices": { "create": {
                "reusable": false,
                "ephemeral": false,
                "preauthorized": true,
                "tags": [tag],
            }}},
        });
        let (key, value) = within("key", UNSURE, keys::mint(&self.api, body, UNSURE))
            .await
            .map_err(|error| {
                if !error.ends_with(UNSURE) {
                    *again = SIGN_IN_AGAIN;
                }
                format!("the route's auth key could not be made: {error}")
            })?;
        tracing::info!(route, key = %key.id, tag, "made an auth key for the route's node");
        let Some(value) = value else {
            self.discard_key(route, &key.id);
            return Err(
                "Tailscale made the route's auth key but did not answer its value".to_string(),
            );
        };
        Ok(NodeKey { key, value })
    }

    /// Deletes a key that is not used, beside the pass.
    pub(super) fn discard_key(&self, route: &str, key_id: &str) {
        let api = self.api.clone();
        let route = route.to_string();
        let key_id = key_id.to_string();
        tokio::spawn(async move {
            let input = keys::KeyInput {
                key_id: key_id.clone(),
            };
            if let Err(error) = keys::delete(&api, input).await {
                tracing::warn!(route, key = %key_id, %error, "an unused auth key could not be deleted; it expires within ten minutes");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_key_asked_for_is_used() {
        let made = |change: fn(&mut Key)| {
            let mut key = Key {
                id: "k1".to_string(),
                reusable: Some(false),
                ephemeral: Some(false),
                preauthorized: Some(true),
                tags: vec!["tag:egress".to_string()],
                ..Key::default()
            };
            change(&mut key);
            let value = KeyValue::new("made-up-value".to_string());
            NodeKey { key, value }.check("tag:egress")
        };
        made(|_| {}).unwrap();
        let others: [fn(&mut Key); 6] = [
            |key| key.tags.push("tag:server".to_string()),
            |key| key.tags.clear(),
            |key| key.reusable = Some(true),
            |key| key.reusable = None,
            |key| key.ephemeral = Some(true),
            |key| key.preauthorized = None,
        ];
        for change in others {
            assert!(made(change).is_err());
        }
    }
}
