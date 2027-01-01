//! The APNs key and the FCM service account are references in the
//! configuration (`secret://NAME`, a value in the `secrets` worker's vault, or
//! `env://NAME`, a variable the `secrets` worker shares), never literals. They
//! are resolved through `secrets::resolve` when a send needs them, which
//! requires `push` among the secret's consumers.
//!
//! Resolved values live only in [`SecretCache`] and in the signers built from
//! them: never in a log, a reply or the configuration. A value is read again
//! after [`RESOLVED_TTL`], and at once after `secrets::on-changed` names it.
//! When the `secrets` worker says a reference can't be read (not set, `push`
//! not a consumer, malformed), the cached value goes at once. When it can't
//! answer (absent, restarting), the last value keeps serving for at most
//! [`STALE_LIMIT`].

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
/// How long after its last successful read a value may keep serving while
/// the `secrets` worker can't answer.
pub const STALE_LIMIT: Duration = Duration::from_secs(3_600);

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

/// Why a reference did not resolve. Both become `CREDENTIALS_UNAVAILABLE`;
/// they differ in what happens to a cached value.
#[derive(Debug)]
pub enum ResolveError {
    /// The `secrets` worker answered that the reference can't be read
    /// (`SECRET_NOT_FOUND`, `SECRET_FORBIDDEN`, `INVALID_REFERENCE`): the
    /// cached value is dropped.
    Refused(PushError),
    /// No useful answer (the worker absent, slow or failing): a recent cached
    /// value keeps serving.
    Unavailable(PushError),
}

impl ResolveError {
    pub fn into_error(self) -> PushError {
        match self {
            Self::Refused(error) | Self::Unavailable(error) => error,
        }
    }
}

pub type ResolveFuture<'a> =
    Pin<Box<dyn Future<Output = Result<SecretValue, ResolveError>> + Send + 'a>>;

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
                None => Err(ResolveError::Unavailable(PushError::unavailable(format!(
                    "{reference}: secrets::resolve answered without a value"
                )))),
            }
        })
    }
}

/// Why a reference did not resolve, from the `secrets` worker's error code.
/// The worker's messages never hold a value; only codes are used here anyway.
fn resolve_error(reference: &str, error: &iii_sdk::Error) -> ResolveError {
    let code = error.code().unwrap_or_default();
    let refused = |message: String| ResolveError::Refused(PushError::unavailable(message));
    let unavailable = |message: String| ResolveError::Unavailable(PushError::unavailable(message));
    match code {
        "SECRET_NOT_FOUND" => refused(format!("{reference} is not set")),
        "SECRET_FORBIDDEN" => refused(format!(
            "{reference} does not list push among its consumers (secrets::access)"
        )),
        "INVALID_REFERENCE" => refused(format!("{reference} is not a valid reference")),
        "function_not_found" => {
            unavailable(format!("{reference}: the secrets worker is not running"))
        }
        "TIMEOUT" => unavailable(format!("{reference}: the secrets worker did not answer")),
        "" => unavailable(format!("{reference}: secrets::resolve failed")),
        other => unavailable(format!("{reference}: secrets::resolve failed ({other})")),
    }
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
            value.map(SecretValue::new).ok_or_else(|| {
                ResolveError::Refused(PushError::unavailable(format!("{reference} is not set")))
            })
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
    stale_limit: Duration,
    entries: Mutex<HashMap<String, Entry>>,
}

impl SecretCache {
    pub fn new(resolver: impl Resolver + 'static) -> Self {
        Self::with_ttl(resolver, RESOLVED_TTL)
    }

    pub fn with_ttl(resolver: impl Resolver + 'static, ttl: Duration) -> Self {
        Self::with_limits(resolver, ttl, STALE_LIMIT)
    }

    pub fn with_limits(
        resolver: impl Resolver + 'static,
        ttl: Duration,
        stale_limit: Duration,
    ) -> Self {
        Self {
            resolver: Box::new(resolver),
            ttl,
            stale_limit,
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// The value of `reference`: cached while younger than the TTL, else
    /// resolved again. When the `secrets` worker refuses the reference, the
    /// cached value is dropped and the send fails. When it can't answer, the
    /// last good value keeps serving (a restart must not stop sends) until
    /// it is [`STALE_LIMIT`] old. A reference never resolved, or evicted by a
    /// change event, fails.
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
            Err(ResolveError::Refused(error)) => {
                if entries.remove(reference).is_some() {
                    tracing::warn!(reference, error = %error, "a credential can no longer be read; dropped it");
                }
                Err(error)
            }
            Err(ResolveError::Unavailable(error)) => match entries.get(reference) {
                Some(stale) if stale.fetched.elapsed() < self.stale_limit => {
                    tracing::warn!(
                        reference,
                        error = %error,
                        "could not refresh a credential; keeping the last value"
                    );
                    Ok(stale.value.clone())
                }
                Some(_) => {
                    entries.remove(reference);
                    tracing::warn!(reference, error = %error, "a credential could not be refreshed for too long; dropped it");
                    Err(error)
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
        /// After `fail_after`: the secrets worker refuses, else it is down.
        refuse: bool,
    }

    impl Counting {
        fn new(calls: &Arc<AtomicUsize>, fail_after: usize, refuse: bool) -> Self {
            Self {
                calls: calls.clone(),
                fail_after,
                refuse,
            }
        }
    }

    impl Resolver for Counting {
        fn resolve<'a>(&'a self, reference: &'a str) -> ResolveFuture<'a> {
            let n = self.calls.fetch_add(1, Ordering::SeqCst);
            let fail = n >= self.fail_after;
            let refuse = self.refuse;
            Box::pin(async move {
                match (fail, refuse) {
                    (false, _) => Ok(SecretValue::new(format!("value-{n}"))),
                    (true, true) => Err(ResolveError::Refused(PushError::unavailable(format!(
                        "{reference} is not set"
                    )))),
                    (true, false) => Err(ResolveError::Unavailable(PushError::unavailable(
                        format!("{reference}: down"),
                    ))),
                }
            })
        }
    }

    #[tokio::test]
    async fn caches_until_the_ttl_then_keeps_the_last_good_value() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = SecretCache::with_ttl(Counting::new(&calls, 1, false), Duration::ZERO);
        assert_eq!(cache.get("secret://A").await.unwrap().expose(), "value-0");
        // Stale at once (TTL zero), the worker is down, the old value serves.
        assert_eq!(cache.get("secret://A").await.unwrap().expose(), "value-0");
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        // A reference never resolved fails.
        assert!(cache.get("secret://B").await.is_err());
    }

    #[tokio::test]
    async fn a_stale_value_serves_for_at_most_the_limit() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = SecretCache::with_limits(
            Counting::new(&calls, 1, false),
            Duration::ZERO,
            Duration::from_millis(40),
        );
        cache.get("secret://A").await.unwrap();
        assert!(cache.get("secret://A").await.is_ok(), "within the limit");
        tokio::time::sleep(Duration::from_millis(60)).await;
        let error = cache.get("secret://A").await.unwrap_err();
        assert_eq!(error.code, crate::error::CREDENTIALS_UNAVAILABLE);
        assert!(
            cache.get("secret://A").await.is_err(),
            "dropped, not served again"
        );
    }

    #[tokio::test]
    async fn a_refusal_drops_the_cached_value_at_once() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = SecretCache::with_ttl(Counting::new(&calls, 1, true), Duration::ZERO);
        cache.get("secret://A").await.unwrap();
        let error = cache.get("secret://A").await.unwrap_err();
        assert_eq!(error.code, crate::error::CREDENTIALS_UNAVAILABLE);
        assert!(error.message.contains("not set"));
        assert_eq!(cache.entries.lock().await.len(), 0);
    }

    #[tokio::test]
    async fn a_change_event_evicts_by_name_or_reference() {
        let calls = Arc::new(AtomicUsize::new(0));
        let cache = SecretCache::new(Counting::new(&calls, usize::MAX, false));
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
        assert!(matches!(mapped, ResolveError::Refused(_)), "{mapped:?}");
        let mapped = mapped.into_error();
        assert_eq!(mapped.code, crate::error::CREDENTIALS_UNAVAILABLE);
        assert!(mapped.message.contains("consumers"));
        for (code, refused) in [
            ("SECRET_NOT_FOUND", true),
            ("INVALID_REFERENCE", true),
            ("function_not_found", false),
            ("TIMEOUT", false),
            ("SOMETHING_ELSE", false),
        ] {
            let mapped = resolve_error(
                "env://K",
                &iii_sdk::Error::Remote {
                    code: code.into(),
                    message: String::new(),
                    stacktrace: None,
                },
            );
            assert_eq!(
                matches!(mapped, ResolveError::Refused(_)),
                refused,
                "{code}"
            );
        }
        let missing = resolve_error(
            "env://K",
            &iii_sdk::Error::Remote {
                code: "function_not_found".into(),
                message: String::new(),
                stacktrace: None,
            },
        );
        assert!(missing.into_error().message.contains("not running"));
    }
}
