//! Token fields (`bot_token`, `user_token`, `app_token`, `signing_secret`) may hold
//! a reference the `secrets` worker resolves (`secrets::resolve`): `secret://NAME`
//! (a value in its encrypted vault) or `env://NAME` (an environment variable it
//! reads). The reference is resolved each time the value is used and never sent
//! to Slack as a token. Resolved values stay in memory, are re-read after a TTL
//! or when `secrets::on-changed` names them, are wiped when replaced, and are
//! never logged or put into an error. A reference that does not resolve is an
//! error naming the field and the reference: it never falls back to anything
//! else. Any other `scheme://` value is rejected the same way, never used as a
//! literal.
//!
//! Modelled on `crates/judge-provider/src/secrets.rs` and `database/src/secrets.rs`
//! (same wire contract, TTLs and redaction rules). Kept local because those carry
//! their workers' transport and field names.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, ObserverHandle, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A value in the secrets worker's vault.
pub const SCHEME: &str = "secret://";
/// An environment variable the secrets worker reads.
pub const ENV_SCHEME: &str = "env://";
/// The worker name a secret's `consumers` must list for this worker to read it.
pub const CONSUMER: &str = "slack";
/// The internal function that evicts a changed secret.
pub const SECRET_CHANGED_FN: &str = "slack::on-secret-change";
const RESOLVE_ID: &str = "secrets::resolve";
const ON_CHANGED_FN: &str = "secrets::on-changed";
/// A missing secrets worker answers `function_not_found` at once; this bounds a hung one.
const RESOLVE_TIMEOUT_MS: u64 = 3_000;
/// Re-read a resolved value at least this often, bounding staleness if an event is missed.
pub const RESOLVED_TTL: Duration = Duration::from_secs(300);
/// Retry a failed resolution after this long.
pub const FAILED_TTL: Duration = Duration::from_secs(10);
/// While the secrets worker is unreachable, the last resolved value is still
/// served for at most this long after it was last resolved, then calls fail.
pub const STALE_LIMIT: Duration = Duration::from_secs(30 * 60);
/// The field that verifies inbound requests: it fails closed, never served
/// stale beyond [`RESOLVED_TTL`] after its last successful resolution.
pub const FAIL_CLOSED_FIELD: &str = "signing_secret";

/// `^[A-Za-z_][A-Za-z0-9_.-]{0,127}$`, and not a pasted Slack token (`xox…`,
/// `xapp-…`), which is then never looked up or echoed.
fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    let lower = name.to_ascii_lowercase();
    let looks_like_token = lower.starts_with("xox") || lower.starts_with("xapp-");
    name.len() <= 128
        && !looks_like_token
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// `Some(Ok(reference))` for `secret://NAME` or `env://NAME`, in canonical form
/// (lowercase scheme): the cache key and the `ref` sent to `secrets::resolve`.
/// `Some(Err(_))` for a malformed reference (still never a literal token), `None`
/// for anything else. The scheme matches case-insensitively.
pub fn parse_ref(value: &str) -> Option<Result<String, SecretError>> {
    let value = value.trim();
    let scheme = [SCHEME, ENV_SCHEME].into_iter().find(|scheme| {
        value
            .get(..scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
    })?;
    let name = &value[scheme.len()..];
    Some(if valid_name(name) {
        Ok(format!("{scheme}{name}"))
    } else {
        Err(SecretError::InvalidReference)
    })
}

/// The scheme of a `scheme://…` value, matching `^[A-Za-z][A-Za-z0-9+.-]*://`.
fn scheme(value: &str) -> Option<&str> {
    let (scheme, _) = value.trim().split_once("://")?;
    let mut chars = scheme.chars();
    (chars.next()?.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
    .then_some(scheme)
}

/// A resolved value: redacted in `Debug`, overwritten on drop (best effort).
pub struct SecretValue(String);
impl SecretValue {
    pub fn new(value: String) -> Self {
        Self(value)
    }
}
impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretValue([REDACTED])")
    }
}
impl Drop for SecretValue {
    fn drop(&mut self) {
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        let capacity = bytes.capacity();
        bytes.clear();
        bytes.resize(capacity, 0);
        std::hint::black_box(&bytes);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecretError {
    /// `SECRET_NOT_FOUND`.
    NotFound,
    /// `SECRET_FORBIDDEN`: this worker is not among the secret's consumers.
    Forbidden,
    /// Malformed, rejected here or as `INVALID_REFERENCE`.
    InvalidReference,
    /// The secrets worker is not running or did not answer in time.
    Unavailable,
    /// Anything else, by code only (remote messages are not echoed).
    Failed(String),
}
impl SecretError {
    pub fn from_bus(error: &Error) -> Self {
        match error {
            Error::Remote { code, message, .. } => {
                let says =
                    |wanted: &str| code.eq_ignore_ascii_case(wanted) || message.contains(wanted);
                if says("SECRET_NOT_FOUND") {
                    Self::NotFound
                } else if says("SECRET_FORBIDDEN") {
                    Self::Forbidden
                } else if says("INVALID_REFERENCE") {
                    Self::InvalidReference
                } else if code.eq_ignore_ascii_case("function_not_found") {
                    Self::Unavailable
                } else {
                    Self::Failed(code.clone())
                }
            }
            Error::Timeout | Error::NotConnected | Error::WebSocket(_) => Self::Unavailable,
            _ => Self::Failed("invocation_failed".into()),
        }
    }

    /// What an operator should do about `field`, naming the reference but never a
    /// value. A malformed reference is not echoed: it may be a pasted token.
    pub fn describe(&self, field: &str, reference: &str) -> String {
        match self {
            Self::NotFound => format!(
                "{field}: {reference} not found in the secrets worker; store it there or fix the reference"
            ),
            Self::Forbidden => format!(
                "{field}: {CONSUMER} is not allowed to read {reference}; add {CONSUMER} to the secret's consumers"
            ),
            Self::InvalidReference => format!(
                "{field} holds a malformed secret reference; the name after {SCHEME} or \
                 {ENV_SCHEME} must match ^[A-Za-z_][A-Za-z0-9_.-]{{0,127}}$ (and not be a token)"
            ),
            Self::Unavailable => {
                format!("{field}: secrets worker is not running; start it to resolve {reference}")
            }
            Self::Failed(code) => {
                format!("{field}: secrets::resolve failed for {reference} ({code})")
            }
        }
    }
}

type FetchFuture = Pin<Box<dyn Future<Output = Result<SecretValue, SecretError>> + Send>>;
/// One `secrets::resolve` round trip for a canonical reference.
pub type Fetch = Arc<dyn Fn(String) -> FetchFuture + Send + Sync>;

/// [`Fetch`] over the bus; the engine stamps the caller the secrets worker authorizes.
pub fn bus_fetch(iii: IIIClient) -> Fetch {
    Arc::new(move |reference: String| {
        let iii = iii.clone();
        Box::pin(async move {
            let response = iii
                .call(CallRequest {
                    function_id: RESOLVE_ID.into(),
                    payload: json!({ "ref": reference }),
                    action: None,
                    timeout_ms: Some(RESOLVE_TIMEOUT_MS),
                })
                .await
                .map_err(|error| SecretError::from_bus(&error))?;
            match response {
                Value::Object(mut fields) => match fields.remove("value") {
                    Some(Value::String(value)) if !value.is_empty() => Ok(SecretValue::new(value)),
                    _ => Err(SecretError::Failed("malformed_response".into())),
                },
                _ => Err(SecretError::Failed("malformed_response".into())),
            }
        })
    })
}

/// What is known about one reference.
#[derive(Default)]
struct Entry {
    /// The last successful resolution and when it happened. Only a success
    /// sets it; an outage never renews it.
    good: Option<(SecretValue, Instant)>,
    /// The last failure and when it happened; a success clears it.
    failure: Option<(SecretError, Instant)>,
}

impl Entry {
    /// The answer while `failure` stands: during an outage the last good value
    /// if it is younger than `stale_limit`, else the failure.
    fn failed(&self, error: &SecretError, stale_limit: Duration) -> Result<String, SecretError> {
        match (&self.good, error) {
            (Some((value, at)), SecretError::Unavailable) if at.elapsed() < stale_limit => {
                Ok(value.0.clone())
            }
            _ => Err(error.clone()),
        }
    }

    /// An answer that needs no fetch, if there is one.
    fn fresh(&self, stale_limit: Duration) -> Option<Result<String, SecretError>> {
        match (&self.failure, &self.good) {
            (Some((error, at)), _) if at.elapsed() < FAILED_TTL => {
                Some(self.failed(error, stale_limit))
            }
            (None, Some((value, at))) if at.elapsed() < RESOLVED_TTL => Some(Ok(value.0.clone())),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Inner {
    /// Canonical reference → what is known about it.
    entries: HashMap<String, Entry>,
    /// Canonical reference → evictions so far. A fetch that started before an
    /// eviction must not store what it read: it may be the replaced value.
    generations: HashMap<String, u64>,
    /// Canonical reference → the ticket of the last fetch started, and of the
    /// last fetch whose outcome was stored. Outcomes are stored in the order
    /// their fetches started: one that finishes after a later-started fetch was
    /// already stored is dropped, so a slow success can never restore a value a
    /// newer fetch found revoked.
    tickets: HashMap<String, Tickets>,
}

#[derive(Default, Clone, Copy)]
struct Tickets {
    started: u64,
    stored: u64,
}

/// Resolved references; the lock is never held across an await.
pub struct SecretCache {
    fetch: Fetch,
    inner: Mutex<Inner>,
}
impl SecretCache {
    pub fn new(fetch: Fetch) -> Self {
        Self {
            fetch,
            inner: Mutex::default(),
        }
    }

    /// The value `field` stands for: the literal, or a resolved reference. `Err`
    /// is the actionable reason a reference failed or a `scheme://` value is
    /// unsupported; it never contains the configured or resolved value.
    pub async fn value(&self, field: &str, configured: &str) -> Result<String, String> {
        match parse_ref(configured) {
            None => match scheme(configured) {
                // Nothing of the value is echoed, not even its scheme: a pasted
                // token can look like one (`xoxb-…://`).
                Some(_) => Err(format!(
                    "{field} holds an unsupported reference; use {SCHEME}NAME or {ENV_SCHEME}NAME"
                )),
                None => Ok(configured.trim().to_owned()),
            },
            Some(Err(error)) => Err(error.describe(field, "")),
            Some(Ok(reference)) => {
                let stale_limit = if field == FAIL_CLOSED_FIELD {
                    RESOLVED_TTL
                } else {
                    STALE_LIMIT
                };
                self.resolve(&reference, stale_limit)
                    .await
                    .map_err(|error| error.describe(field, &reference))
            }
        }
    }

    /// Whether `configured` is a reference that failed only because the secrets
    /// worker was not there: it may well resolve in a moment.
    pub fn is_unanswered(&self, configured: &str) -> bool {
        let Some(Ok(reference)) = parse_ref(configured) else {
            return false;
        };
        let inner = self.inner.lock().unwrap();
        let failure = inner.entries.get(&reference).map(|entry| &entry.failure);
        matches!(failure, Some(Some((SecretError::Unavailable, _))))
    }

    async fn resolve(&self, reference: &str, stale_limit: Duration) -> Result<String, SecretError> {
        let (generation, ticket) = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(answer) = inner
                .entries
                .get(reference)
                .and_then(|entry| entry.fresh(stale_limit))
            {
                return answer;
            }
            let generation = inner.generations.get(reference).copied().unwrap_or(0);
            let tickets = inner.tickets.entry(reference.to_owned()).or_default();
            tickets.started += 1;
            (generation, tickets.started)
        };
        let outcome = (self.fetch)(reference.to_owned()).await;
        let mut inner = self.inner.lock().unwrap();
        // Evicted while this fetch was in flight: what it read may be the value
        // the eviction replaced, so leave the cache to the next fetch.
        if inner.generations.get(reference).copied().unwrap_or(0) != generation {
            return match outcome {
                Ok(value) => Ok(value.0.clone()),
                Err(error) => Err(error),
            };
        }
        // A fetch that started later has already been stored: this outcome is
        // older news (say, a success from before a revocation). Answer with
        // what is stored now instead of storing, or returning, this one.
        let tickets = inner.tickets.entry(reference.to_owned()).or_default();
        if tickets.stored > ticket {
            let entry = inner.entries.entry(reference.to_owned()).or_default();
            return match (&entry.failure, &entry.good) {
                (Some((error, _)), _) => entry.failed(error, stale_limit),
                (None, Some((value, _))) => Ok(value.0.clone()),
                (None, None) => Err(SecretError::Unavailable),
            };
        }
        tickets.stored = ticket;
        let now = Instant::now();
        let entry = inner.entries.entry(reference.to_owned()).or_default();
        match outcome {
            Ok(value) => {
                let answer = value.0.clone();
                entry.good = Some((value, now));
                entry.failure = None;
                Ok(answer)
            }
            Err(error) => {
                // Only an outage may fall back to the last good value: a
                // missing or forbidden secret was rotated or revoked.
                if error != SecretError::Unavailable {
                    entry.good = None;
                }
                let answer = entry.failed(&error, stale_limit);
                entry.failure = Some((error, now));
                answer
            }
        }
    }

    /// Drop (and wipe) one reference's entry so the next use re-resolves it, and
    /// keep any fetch already in flight from storing a stale value.
    pub fn evict(&self, reference: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.entries.remove(reference);
        *inner.generations.entry(reference.to_owned()).or_default() += 1;
    }

    /// Pretend `reference` was last resolved, and last failed, `age` ago (tests
    /// of the TTLs and the stale limit).
    #[doc(hidden)]
    pub fn age_entry(&self, reference: &str, age: Duration) {
        let then = Instant::now().checked_sub(age).expect("age fits");
        if let Some(entry) = self.inner.lock().unwrap().entries.get_mut(reference) {
            if let Some((_, at)) = &mut entry.good {
                *at = then;
            }
            if let Some((_, at)) = &mut entry.failure {
                *at = then;
            }
        }
    }

    /// Pretend `reference` last failed `age` ago, leaving its last success alone.
    #[doc(hidden)]
    pub fn age_failure(&self, reference: &str, age: Duration) {
        let then = Instant::now().checked_sub(age).expect("age fits");
        if let Some(entry) = self.inner.lock().unwrap().entries.get_mut(reference)
            && let Some((_, at)) = &mut entry.failure
        {
            *at = then;
        }
    }
}

/// The `secrets::on-changed` event (the observed call's output); it never carries
/// a value. Other fields (`action`, `fingerprint`, `updated_at`) are ignored.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct SecretChangedEvent {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
}
/// What `slack::on-secret-change` receives: the `Observed` envelope of a
/// `secrets::on-changed` call, captured as output only.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct SecretChangedObserved {
    #[serde(default)]
    pub output: Option<SecretChangedEvent>,
}
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SecretChangedResponse {
    pub ok: bool,
}

/// Register `slack::on-secret-change` to evict the changed reference, then
/// observe `secrets::on-changed` with it. While the optional `secrets` worker is
/// absent the observer stays `pending` and activates once it registers; the TTLs
/// bound staleness meanwhile.
pub fn observe_secret_changes(iii: &IIIClient, cache: Arc<SecretCache>) -> ObserverHandle {
    iii.register_function(
        SECRET_CHANGED_FN,
        RegisterFunction::new_async(move |event: SecretChangedObserved| {
            let cache = cache.clone();
            async move {
                let reference = changed_reference(event);
                if let Some(reference) = &reference {
                    cache.evict(reference);
                }
                Ok::<_, Error>(SecretChangedResponse {
                    ok: reference.is_some(),
                })
            }
        })
        .description(
            "Internal: drop a cached secret:// or env:// token after the secrets worker changed it.",
        )
        .metadata(json!({ "internal": true })),
    );
    iii.observe(secret_changes_source(), SECRET_CHANGED_FN)
}

/// The canonical reference a change event is about: its `ref` (which names the
/// store), or else its `name` as a vault secret.
fn changed_reference(observed: SecretChangedObserved) -> Option<String> {
    let event = observed.output?;
    if let Some(Ok(reference)) = event.reference.as_deref().and_then(parse_ref) {
        return Some(reference);
    }
    event
        .name
        .filter(|name| valid_name(name))
        .map(|name| format!("{SCHEME}{name}"))
}

fn secret_changes_source() -> Source {
    Source::function(ON_CHANGED_FN).capture([Capture::Output])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(output: Value) -> Value {
        json!({
            "observer_id": "obs-1",
            "activation_id": "act-1",
            "function_id": ON_CHANGED_FN,
            "invocation_id": "inv-1",
            "status": "success",
            "started_at_ms": 1,
            "duration_ms": 0.5,
            "output": output,
        })
    }

    #[test]
    fn a_change_event_names_the_reference() {
        let reference =
            |event: Value| changed_reference(serde_json::from_value(envelope(event)).unwrap());
        assert_eq!(
            reference(
                json!({ "name": "SLACK_BOT_TOKEN", "action": "rotated", "fingerprint": "f" })
            ),
            Some("secret://SLACK_BOT_TOKEN".into())
        );
        assert_eq!(
            reference(json!({ "name": "X", "ref": "ENV://SLACK_USER" })),
            Some("env://SLACK_USER".into())
        );
        assert_eq!(
            reference(json!({ "ref": "secret://SLACK_USER" })),
            Some("secret://SLACK_USER".into())
        );
        assert_eq!(reference(json!({})), None);
        assert_eq!(
            secret_changes_source(),
            Source::function(ON_CHANGED_FN).capture([Capture::Output])
        );
    }

    #[test]
    fn references_parse_and_malformed_ones_are_never_literal_tokens() {
        assert_eq!(
            parse_ref("secret://SLACK_BOT_TOKEN"),
            Some(Ok("secret://SLACK_BOT_TOKEN".into()))
        );
        assert_eq!(
            parse_ref(" Secret://a.b-c\n"),
            Some(Ok("secret://a.b-c".into()))
        );
        assert_eq!(
            parse_ref("Env://SLACK_BOT"),
            Some(Ok("env://SLACK_BOT".into()))
        );
        assert_eq!(parse_ref("xoxb-1-2-abc"), None);
        for bad in [
            "secret://",
            "env://",
            "secret://9x",
            "secret://a b",
            "secret://xoxb-1-2-abc",
            "env://XAPP-1-A",
            &format!("secret://{}", "a".repeat(129)),
        ] {
            assert_eq!(
                parse_ref(bad),
                Some(Err(SecretError::InvalidReference)),
                "{bad}"
            );
        }
        assert_eq!(
            format!("{:?}", SecretValue::new("xoxb-live".into())),
            "SecretValue([REDACTED])"
        );
    }

    #[test]
    fn bus_failures_map_to_actionable_reasons() {
        let remote = |code: &str| Error::Remote {
            code: code.into(),
            message: String::new(),
            stacktrace: None,
        };
        assert_eq!(
            SecretError::from_bus(&remote("SECRET_NOT_FOUND")),
            SecretError::NotFound
        );
        assert_eq!(
            SecretError::from_bus(&remote("SECRET_FORBIDDEN")),
            SecretError::Forbidden
        );
        assert_eq!(
            SecretError::from_bus(&remote("function_not_found")),
            SecretError::Unavailable
        );
        assert_eq!(
            SecretError::from_bus(&Error::Timeout),
            SecretError::Unavailable
        );
        assert_eq!(
            SecretError::Forbidden.describe("bot_token", "secret://SLACK_BOT_TOKEN"),
            "bot_token: slack is not allowed to read secret://SLACK_BOT_TOKEN; add slack to the secret's consumers"
        );
    }

    type Answers = Arc<Mutex<HashMap<String, Result<String, SecretError>>>>;

    fn fake(answers: Answers) -> Fetch {
        Arc::new(move |reference: String| {
            let outcome = answers
                .lock()
                .unwrap()
                .get(&reference)
                .cloned()
                .unwrap_or(Err(SecretError::Unavailable));
            Box::pin(async move { outcome.map(SecretValue::new) })
        })
    }

    #[tokio::test]
    async fn values_resolve_cache_survive_outages_and_never_fall_back() {
        let answers: Answers = Arc::default();
        let cache = SecretCache::new(fake(answers.clone()));
        let set = |outcome: Result<&str, SecretError>| {
            answers
                .lock()
                .unwrap()
                .insert("secret://BOT".into(), outcome.map(str::to_owned));
        };

        assert_eq!(
            cache.value("bot_token", "xoxb-literal").await,
            Ok("xoxb-literal".into())
        );
        let error = cache.value("bot_token", "secret://BOT").await.unwrap_err();
        assert!(
            error.starts_with("bot_token: secrets worker is not running"),
            "{error}"
        );

        set(Ok("xoxb-from-secrets"));
        assert!(
            cache.value("bot_token", "secret://BOT").await.is_err(),
            "failure still fresh"
        );
        cache.age_entry("secret://BOT", FAILED_TTL);
        assert_eq!(
            cache.value("bot_token", "secret://BOT").await,
            Ok("xoxb-from-secrets".into())
        );

        // An outage keeps the last resolved value.
        set(Err(SecretError::Unavailable));
        cache.age_entry("secret://BOT", RESOLVED_TTL);
        assert_eq!(
            cache.value("bot_token", "secret://BOT").await,
            Ok("xoxb-from-secrets".into())
        );

        // A revocation lands once the change event evicts the entry.
        set(Err(SecretError::Forbidden));
        cache.evict("secret://BOT");
        let error = cache.value("bot_token", "secret://BOT").await.unwrap_err();
        assert!(
            error.contains("add slack to the secret's consumers"),
            "{error}"
        );
        assert!(!error.contains("xoxb-from-secrets"));
    }

    #[tokio::test]
    async fn an_outage_serves_the_last_value_only_up_to_the_stale_limit() {
        let answers: Answers = Arc::default();
        let set = |outcome: Result<&str, SecretError>| {
            answers
                .lock()
                .unwrap()
                .insert("secret://BOT".into(), outcome.map(str::to_owned));
        };
        let cache = SecretCache::new(fake(answers.clone()));
        set(Ok("xoxb-1"));
        assert_eq!(
            cache.value("bot_token", "secret://BOT").await,
            Ok("xoxb-1".into())
        );

        // The secrets worker goes away: the value is still served...
        set(Err(SecretError::Unavailable));
        cache.age_entry("secret://BOT", STALE_LIMIT - Duration::from_millis(200));
        assert_eq!(
            cache.value("bot_token", "secret://BOT").await,
            Ok("xoxb-1".into())
        );
        // ...without renewing when it was last resolved: once the stale limit
        // after that success has passed, the next attempt fails.
        tokio::time::sleep(Duration::from_millis(300)).await;
        cache.age_failure("secret://BOT", FAILED_TTL);
        let error = cache.value("bot_token", "secret://BOT").await.unwrap_err();
        assert!(error.contains("secrets worker is not running"), "{error}");
    }

    #[tokio::test]
    async fn the_signing_secret_fails_closed_after_its_ttl() {
        let answers: Answers = Arc::default();
        answers
            .lock()
            .unwrap()
            .insert("secret://SIGN".into(), Ok("s3cret".into()));
        let cache = SecretCache::new(fake(answers.clone()));
        assert_eq!(
            cache.value("signing_secret", "secret://SIGN").await,
            Ok("s3cret".into())
        );
        answers
            .lock()
            .unwrap()
            .insert("secret://SIGN".into(), Err(SecretError::Unavailable));
        cache.age_entry("secret://SIGN", RESOLVED_TTL);
        let error = cache
            .value("signing_secret", "secret://SIGN")
            .await
            .unwrap_err();
        assert!(error.contains("secrets worker is not running"), "{error}");
        // A token in the same position is still served from the last success.
        answers
            .lock()
            .unwrap()
            .insert("secret://BOT".into(), Ok("xoxb-1".into()));
        assert!(cache.value("bot_token", "secret://BOT").await.is_ok());
        answers
            .lock()
            .unwrap()
            .insert("secret://BOT".into(), Err(SecretError::Unavailable));
        cache.age_entry("secret://BOT", RESOLVED_TTL);
        assert_eq!(
            cache.value("bot_token", "secret://BOT").await,
            Ok("xoxb-1".into())
        );
    }

    #[tokio::test]
    async fn env_and_vault_references_are_separate_entries() {
        let answers: Answers = Arc::default();
        answers
            .lock()
            .unwrap()
            .insert("env://SLACK_BOT".into(), Ok("xoxb-env".into()));
        answers
            .lock()
            .unwrap()
            .insert("secret://SLACK_BOT".into(), Ok("xoxb-vault".into()));
        let cache = SecretCache::new(fake(answers));
        assert_eq!(
            cache.value("bot_token", "ENV://SLACK_BOT").await,
            Ok("xoxb-env".into())
        );
        assert_eq!(
            cache.value("bot_token", "secret://SLACK_BOT").await,
            Ok("xoxb-vault".into())
        );
    }

    #[tokio::test]
    async fn a_fetch_in_flight_during_an_eviction_does_not_store_the_old_value() {
        // The first fetch waits until released and then answers the old value;
        // later fetches answer the new one.
        let release = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(Mutex::new(0u32));
        let fetch: Fetch = {
            let release = release.clone();
            let calls = calls.clone();
            Arc::new(move |_reference: String| {
                let release = release.clone();
                let call = {
                    let mut calls = calls.lock().unwrap();
                    *calls += 1;
                    *calls
                };
                Box::pin(async move {
                    if call == 1 {
                        release.notified().await;
                        Ok(SecretValue::new("xoxb-old".into()))
                    } else {
                        Ok(SecretValue::new("xoxb-new".into()))
                    }
                })
            })
        };
        let cache = Arc::new(SecretCache::new(fetch));
        let first = tokio::spawn({
            let cache = cache.clone();
            async move { cache.value("bot_token", "secret://BOT").await }
        });
        while *calls.lock().unwrap() == 0 {
            tokio::task::yield_now().await;
        }
        cache.evict("secret://BOT");
        release.notify_one();
        assert_eq!(first.await.unwrap(), Ok("xoxb-old".into()));
        assert_eq!(
            cache.value("bot_token", "secret://BOT").await,
            Ok("xoxb-new".into()),
            "the in-flight read was not cached"
        );
        assert_eq!(*calls.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn an_older_success_cannot_restore_a_revoked_value() {
        // Fetch A starts first and is slow, then succeeds with the old value;
        // fetch B starts second, is fast, and finds the secret revoked.
        let release = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(Mutex::new(0u32));
        let fetch: Fetch = {
            let release = release.clone();
            let calls = calls.clone();
            Arc::new(move |_reference: String| {
                let release = release.clone();
                let call = {
                    let mut calls = calls.lock().unwrap();
                    *calls += 1;
                    *calls
                };
                Box::pin(async move {
                    match call {
                        1 => {
                            release.notified().await;
                            Ok(SecretValue::new("xoxb-old".into()))
                        }
                        2 => Err(SecretError::Forbidden),
                        _ => Ok(SecretValue::new("xoxb-should-not-be-fetched".into())),
                    }
                })
            })
        };
        let cache = Arc::new(SecretCache::new(fetch));
        let a = tokio::spawn({
            let cache = cache.clone();
            async move { cache.value("bot_token", "secret://BOT").await }
        });
        while *calls.lock().unwrap() == 0 {
            tokio::task::yield_now().await;
        }
        let b = cache.value("bot_token", "secret://BOT").await;
        assert!(b.unwrap_err().contains("not allowed to read"));
        release.notify_one();
        // A finishes after B: neither its caller nor anyone after gets the old value.
        let a = a.await.unwrap();
        assert!(a.unwrap_err().contains("not allowed to read"));
        let next = cache.value("bot_token", "secret://BOT").await;
        assert!(next.unwrap_err().contains("not allowed to read"));
        assert_eq!(*calls.lock().unwrap(), 2, "the revocation is cached");
    }

    #[tokio::test]
    async fn unsupported_schemes_and_malformed_references_echo_no_value() {
        let cache = SecretCache::new(fake(Arc::default()));
        for value in [" vault+kv://xapp-123 ", "xoxb-1-2-abc://x", "env+x://y"] {
            let error = cache.value("app_token", value).await.unwrap_err();
            assert_eq!(
                error,
                "app_token holds an unsupported reference; use secret://NAME or env://NAME"
            );
        }
        let error = cache
            .value("user_token", "secret://xoxp-pasted-token")
            .await
            .unwrap_err();
        assert!(error.contains("malformed secret reference"), "{error}");
        assert!(!error.contains("xoxp-pasted-token"), "{error}");
    }
}
