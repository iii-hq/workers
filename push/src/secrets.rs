//! The APNs key and the FCM service account are references in the
//! configuration (`secret://NAME`, a value in the `secrets` worker's vault, or
//! `env://NAME`, a variable the `secrets` worker shares), never literals. They
//! are resolved through `secrets::resolve` when a send needs them, which
//! requires `push` among the secret's consumers.
//!
//! Resolved values live only in [`SecretCache`] and in the signers built from
//! them: never in a log, a reply or the configuration. A value is read again
//! after [`RESOLVED_TTL`], and at once after `secrets::on-changed` names it.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use iii_sdk::{CallRequest, IIIClient};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::error::PushError;

pub const RESOLVE_ID: &str = "secrets::resolve";
/// The `secrets` worker's change event; this worker observes it.
pub const ON_CHANGED_ID: &str = "secrets::on-changed";
const VAULT: &str = "secret://";
const ENV: &str = "env://";
/// A missing secrets worker answers `function_not_found` at once; this only
/// bounds a hung one.
const RESOLVE_TIMEOUT_MS: u64 = 3_000;
/// Read a value again at least this often, in case a change event was missed.
pub const RESOLVED_TTL: Duration = Duration::from_secs(300);

/// The canonical spelling (`secret://NAME` or `env://NAME`, lowercase scheme)
/// of a well-formed reference, or why it is not one. `NAME` matches
/// `^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`, as the `secrets` worker requires.
pub fn parse_reference(value: &str) -> Result<String, String> {
    let value = value.trim();
    let scheme = [VAULT, ENV]
        .into_iter()
        .find(|scheme| {
            value
                .get(..scheme.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
        })
        .ok_or_else(|| "must be a secret://NAME or env://NAME reference".to_string())?;
    let name = &value[scheme.len()..];
    let mut chars = name.chars();
    let valid = name.len() <= 128
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    if valid {
        Ok(format!("{scheme}{name}"))
    } else {
        Err(format!("{scheme}{name} is not a valid reference name"))
    }
}

/// A resolved value. `Debug` never prints it, and dropping it overwrites it.
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    /// SHA-256 of the value: tells a rotated value from the one in use
    /// without keeping a second copy.
    pub fn fingerprint(&self) -> [u8; 32] {
        Sha256::digest(self.0.as_bytes()).into()
    }
}

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretValue([REDACTED])")
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        // Best-effort wipe of the whole allocation, without a zeroize
        // dependency. black_box keeps the stores from being elided.
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        let capacity = bytes.capacity();
        bytes.clear();
        bytes.resize(capacity, 0);
        std::hint::black_box(&bytes);
    }
}

pub type ResolveFuture<'a> =
    Pin<Box<dyn Future<Output = Result<SecretValue, PushError>> + Send + 'a>>;

/// Where references resolve: the `secrets` worker in production, a map in tests.
pub trait Resolver: Send + Sync {
    fn resolve<'a>(&'a self, reference: &'a str) -> ResolveFuture<'a>;
}

/// Resolves through `secrets::resolve` on the bus.
pub struct BusResolver(Arc<IIIClient>);

impl BusResolver {
    pub fn new(iii: Arc<IIIClient>) -> Self {
        Self(iii)
    }
}

impl Resolver for BusResolver {
    fn resolve<'a>(&'a self, reference: &'a str) -> ResolveFuture<'a> {
        Box::pin(async move {
            let reply = self
                .0
                .call(CallRequest {
                    function_id: RESOLVE_ID.to_string(),
                    payload: json!({ "ref": reference }),
                    action: None,
                    timeout_ms: Some(RESOLVE_TIMEOUT_MS),
                })
                .await
                .map_err(|error| resolve_error(reference, &error))?;
            match reply.get("value").and_then(Value::as_str) {
                Some(value) => Ok(SecretValue::new(value.to_owned())),
                None => Err(PushError::unavailable(format!(
                    "{reference}: secrets::resolve answered without a value"
                ))),
            }
        })
    }
}

/// Why a reference did not resolve, from the `secrets` worker's error code.
/// The worker's messages never hold a value; only codes are used here anyway.
fn resolve_error(reference: &str, error: &iii_sdk::Error) -> PushError {
    let code = error.code().unwrap_or_default();
    let message = match code {
        "SECRET_NOT_FOUND" => format!("{reference} is not set"),
        "SECRET_FORBIDDEN" => {
            format!("{reference} does not list push among its consumers (secrets::access)")
        }
        "INVALID_REFERENCE" => format!("{reference} is not a valid reference"),
        "function_not_found" => {
            format!("{reference}: the secrets worker is not running")
        }
        "TIMEOUT" => format!("{reference}: the secrets worker did not answer"),
        "" => format!("{reference}: secrets::resolve failed"),
        other => format!("{reference}: secrets::resolve failed ({other})"),
    };
    PushError::unavailable(message)
}

/// Fixed values, for tests.
pub struct StaticResolver(HashMap<String, String>);

impl StaticResolver {
    pub fn new<'a>(entries: impl IntoIterator<Item = (&'a str, String)>) -> Self {
        Self(
            entries
                .into_iter()
                .map(|(reference, value)| (reference.to_owned(), value))
                .collect(),
        )
    }
}

impl Resolver for StaticResolver {
    fn resolve<'a>(&'a self, reference: &'a str) -> ResolveFuture<'a> {
        let value = self.0.get(reference).cloned();
        Box::pin(async move {
            value
                .map(SecretValue::new)
                .ok_or_else(|| PushError::unavailable(format!("{reference} is not set")))
        })
    }
}

struct Entry {
    value: Arc<SecretValue>,
    fetched: Instant,
}

/// Resolved values by canonical reference.
pub struct SecretCache {
    resolver: Box<dyn Resolver>,
    ttl: Duration,
    entries: Mutex<HashMap<String, Entry>>,
}

impl SecretCache {
    pub fn new(resolver: impl Resolver + 'static) -> Self {
        Self::with_ttl(resolver, RESOLVED_TTL)
    }

    pub fn with_ttl(resolver: impl Resolver + 'static, ttl: Duration) -> Self {
        Self {
            resolver: Box::new(resolver),
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The value of `reference`: cached while younger than the TTL, else
    /// resolved again. When a refresh fails, the last good value keeps
    /// serving (the `secrets` worker restarting must not stop sends); a
    /// reference never resolved, or evicted by a change event, fails.
    pub async fn get(&self, reference: &str) -> Result<Arc<SecretValue>, PushError> {
        // One lock across the resolve: concurrent sends wait for one answer
        // instead of each asking the secrets worker.
        let mut entries = self.entries.lock().await;
        if let Some(entry) = entries.get(reference)
            && entry.fetched.elapsed() < self.ttl
        {
            return Ok(entry.value.clone());
        }
        match self.resolver.resolve(reference).await {
            Ok(value) => {
                let value = Arc::new(value);
                entries.insert(
                    reference.to_owned(),
                    Entry {
                        value: value.clone(),
                        fetched: Instant::now(),
                    },
                );
                Ok(value)
            }
            Err(error) => match entries.get(reference) {
                Some(stale) => {
                    tracing::warn!(
                        reference,
                        error = %error,
                        "could not refresh a credential; keeping the last value"
                    );
                    Ok(stale.value.clone())
                }
                None => Err(error),
            },
        }
    }

    /// Forget every reference to the secret `name` (in both stores), or the
    /// one `reference` names. Returns whether anything was cached.
    pub async fn evict(&self, name: Option<&str>, reference: Option<&str>) -> bool {
        let mut entries = self.entries.lock().await;
        let before = entries.len();
        if let Some(canonical) = reference.and_then(|r| parse_reference(r).ok()) {
            entries.remove(&canonical);
        }
        if let Some(name) = name {
            entries.remove(&format!("{VAULT}{name}"));
            entries.remove(&format!("{ENV}{name}"));
        }
        entries.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn references_are_canonical_and_names_checked() {
        assert_eq!(
            parse_reference(" Secret://APNS_KEY_P8 ").unwrap(),
            "secret://APNS_KEY_P8"
        );
        assert_eq!(parse_reference("ENV://FCM.sa-1").unwrap(), "env://FCM.sa-1");
        for bad in [
            "-----BEGIN PRIVATE KEY-----",
            "APNS_KEY_P8",
            "secret://",
            "secret://1abc",
            "secret://a b",
            "file:///etc/key.p8",
        ] {
            assert!(parse_reference(bad).is_err(), "{bad}");
        }
        assert!(parse_reference(&format!("secret://{}", "a".repeat(129))).is_err());
    }

    #[test]
    fn values_never_print() {
        let value = SecretValue::new("-----BEGIN PRIVATE KEY-----abc".into());
        assert_eq!(format!("{value:?}"), "SecretValue([REDACTED])");
        assert_eq!(
            value.fingerprint(),
            SecretValue::new(value.expose().into()).fingerprint()
        );
    }

    struct Counting {
        calls: Arc<AtomicUsize>,
        fail_after: usize,
    }

    impl Resolver for Counting {
        fn resolve<'a>(&'a self, reference: &'a str) -> ResolveFuture<'a> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let fail = n >= self.fail_after;
            Box::pin(async move {
                if fail {
                    Err(PushError::unavailable(format!("{reference}: down")))
                } else {
                    Ok(SecretValue::new(format!("value-{n}")))
                }
            })
        }
    }

    #[tokio::test]
    async fn caches_until_the_ttl_then_keeps_the_last_good_value() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = SecretCache::with_ttl(
            Counting {
                calls: calls.clone(),
                fail_after: 1,
            },
            Duration::ZERO,
        );
        assert_eq!(cache.get("secret://A").await.unwrap().expose(), "value-0");
        // Stale at once (TTL zero), the refresh fails, the old value serves.
        assert_eq!(cache.get("secret://A").await.unwrap().expose(), "value-0");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // A reference never resolved fails.
        assert!(cache.get("secret://B").await.is_err());
    }

    #[tokio::test]
    async fn a_change_event_evicts_by_name_or_reference() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = SecretCache::new(Counting {
            calls: calls.clone(),
            fail_after: usize::MAX,
        });
        cache.get("secret://A").await.unwrap();
        cache.get("secret://A").await.unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "cached within the TTL");
        assert!(cache.evict(Some("A"), None).await);
        assert_eq!(cache.get("secret://A").await.unwrap().expose(), "value-1");
        assert!(cache.evict(None, Some("SECRET://A")).await);
        assert!(!cache.evict(Some("OTHER"), None).await);
    }

    #[test]
    fn resolve_errors_name_the_reference_never_a_value() {
        let error = iii_sdk::Error::Remote {
            code: "SECRET_FORBIDDEN".into(),
            message: "caller push is not a consumer".into(),
            stacktrace: None,
        };
        let mapped = resolve_error("secret://APNS_KEY_P8", &error);
        assert_eq!(mapped.code, crate::error::CREDENTIALS_UNAVAILABLE);
        assert!(mapped.message.contains("consumers"));
        let missing = resolve_error(
            "env://K",
            &iii_sdk::Error::Remote {
                code: "function_not_found".into(),
                message: String::new(),
                stacktrace: None,
            },
        );
        assert!(missing.message.contains("not running"));
    }
}
