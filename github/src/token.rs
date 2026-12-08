//! The token every child `gh` runs with.
//!
//! The configuration's `token` is one of:
//!
//! - empty: no `GH_TOKEN` is set, so `gh` uses the worker's own environment
//!   (an exported `GH_TOKEN`, or `gh auth login` on the host);
//! - a reference, `secret://NAME` or `env://NAME`: resolved through the
//!   `secrets` worker (`secrets::resolve`), so the value never sits in the
//!   configuration. The worker must be among the secret's consumers. A
//!   resolved value is kept in memory until `secrets::on-changed` names the
//!   secret, so a rotated one is used by the next call, and re-read after
//!   five minutes in case an event was missed. While the secrets worker
//!   cannot be reached (not running, a timeout, no connection) the last
//!   resolved value is kept: it cannot rotate or revoke anything meanwhile.
//!   Any other failure replaces it;
//! - anything else: the token itself, as before.
//!
//! A value that looks like a reference but is not one this worker resolves
//! (another scheme, a malformed name) is refused, never handed to `gh` as a
//! token. Errors name the reference and say what to do; they never carry a
//! resolved value, and nothing here logs one.

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, Capture, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::gh::GhError;

const RESOLVE_ID: &str = "secrets::resolve";
/// A missing secrets worker answers `function_not_found` at once; this bounds a hung one.
const RESOLVE_TIMEOUT_MS: u64 = 3_000;
/// Re-read a resolved value at least this often, bounding staleness if an event is missed.
const RESOLVED_TTL: Duration = Duration::from_secs(300);
/// Ask again after a failed resolution this soon.
const FAILED_TTL: Duration = Duration::from_secs(10);
const ON_CHANGED_FN: &str = "secrets::on-changed";
/// Internal: evicts a cached token when the secrets worker reports a change.
pub const ON_SECRET_CHANGE_ID: &str = "github::on-secret-change";

/// What `gh` runs with.
#[derive(Clone, PartialEq, Eq)]
pub enum Token {
    /// Set no `GH_TOKEN`; `gh` uses the worker's environment.
    Ambient,
    /// Set `GH_TOKEN` to this.
    Value(String),
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ambient => f.write_str("Ambient"),
            Self::Value(_) => f.write_str("Value([REDACTED])"),
        }
    }
}

/// Resolves a reference (`secret://NAME` or `env://NAME`) to its value.
pub type Resolve = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<String, GhError>> + Send>> + Send + Sync,
>;

/// The configured `token` read as a reference: `None` when it is not written
/// as `scheme://…` (a literal token or empty), `Some(Ok(reference))` for a
/// `secret://NAME` or `env://NAME` with a valid NAME (scheme in any case),
/// `Some(Err(_))` for any other `scheme://…`.
pub fn reference(configured: &str) -> Option<Result<String, GhError>> {
    let value = configured.trim();
    let (scheme, name) = value.split_once("://")?;
    let store = if scheme.eq_ignore_ascii_case("secret") {
        "secret"
    } else if scheme.eq_ignore_ascii_case("env") {
        "env"
    } else {
        // Only a well-formed scheme is echoed: the rest may be a pasted token.
        let mut chars = scheme.chars();
        let shown = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
        let what = if shown {
            format!("a `{scheme}://` value")
        } else {
            "not a reference".to_string()
        };
        return Some(Err(GhError::new(
            "invalid_token_reference",
            format!(
                "the github configuration's token is {what}; \
                 a reference must be secret://NAME or env://NAME"
            ),
        )));
    };
    let mut chars = name.chars();
    let valid = name.len() <= 128
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    Some(if valid {
        Ok(format!("{store}://{name}"))
    } else {
        Err(GhError::new(
            "invalid_token_reference",
            format!(
                "the github configuration's token `{store}://…` names no valid secret; \
                 NAME must match ^[A-Za-z_][A-Za-z0-9_.-]{{0,127}}$"
            ),
        ))
    })
}

struct Entry {
    outcome: Result<String, GhError>,
    fetched_at: Instant,
}

/// Resolved references, by reference (`secret://NAME`, `env://NAME`). The
/// lock is never held across an await.
#[derive(Default)]
struct Cache {
    entries: HashMap<String, Entry>,
    /// Bumped by every eviction, so a resolution that started before a change
    /// does not put its stale value back. Under the same lock as `entries`.
    generations: HashMap<String, u64>,
}

pub struct Tokens {
    resolve: Resolve,
    cache: Mutex<Cache>,
    resolved_ttl: Duration,
    failed_ttl: Duration,
}

impl Tokens {
    pub fn new(resolve: Resolve) -> Self {
        Self::with_ttls(resolve, RESOLVED_TTL, FAILED_TTL)
    }

    /// How long a resolved value, and a failure, are kept before asking again.
    pub fn with_ttls(resolve: Resolve, resolved_ttl: Duration, failed_ttl: Duration) -> Self {
        Self {
            resolve,
            cache: Mutex::default(),
            resolved_ttl,
            failed_ttl,
        }
    }

    /// The token for the configured value.
    pub async fn token(&self, configured: &str) -> Result<Token, GhError> {
        match reference(configured) {
            Some(Ok(reference)) => self.resolved(&reference).await.map(Token::Value),
            Some(Err(err)) => Err(err),
            None if configured.is_empty() => Ok(Token::Ambient),
            None => Ok(Token::Value(configured.to_string())),
        }
    }

    async fn resolved(&self, reference: &str) -> Result<String, GhError> {
        if let Some(outcome) = self.fresh(reference) {
            return outcome;
        }
        let generation = self.generation(reference);
        let outcome = (self.resolve)(reference.to_string()).await;
        let mut cache = self.cache.lock().unwrap();
        if cache
            .generations
            .get(reference)
            .copied()
            .unwrap_or_default()
            != generation
        {
            // The secret changed while it was being read: use this answer once,
            // keep nothing, and read it again next time.
            return outcome;
        }
        let entries = &mut cache.entries;
        let now = Instant::now();
        // The secrets worker cannot rotate or revoke while it is unreachable:
        // keep a resolved value through an outage instead of failing every call.
        // Any other failure (a refusal, a vault error) replaces it.
        if let Err(err) = &outcome
            && err.code == "token_unavailable"
            && let Some(entry) = entries.get_mut(reference)
            && let Ok(value) = &entry.outcome
        {
            entry.fetched_at = now;
            return Ok(value.clone());
        }
        entries.insert(
            reference.to_string(),
            Entry {
                outcome: outcome.clone(),
                fetched_at: now,
            },
        );
        outcome
    }

    fn fresh(&self, reference: &str) -> Option<Result<String, GhError>> {
        let cache = self.cache.lock().unwrap();
        let entry = cache.entries.get(reference)?;
        let ttl = if entry.outcome.is_ok() {
            self.resolved_ttl
        } else {
            self.failed_ttl
        };
        (entry.fetched_at.elapsed() < ttl).then(|| entry.outcome.clone())
    }

    fn generation(&self, reference: &str) -> u64 {
        let cache = self.cache.lock().unwrap();
        cache
            .generations
            .get(reference)
            .copied()
            .unwrap_or_default()
    }

    /// Forget a reference, so the next `gh` run resolves it again.
    pub fn evict(&self, reference: &str) {
        let mut cache = self.cache.lock().unwrap();
        *cache.generations.entry(reference.to_string()).or_default() += 1;
        cache.entries.remove(reference);
    }
}

/// A resolver that asks the `secrets` worker, as this worker.
pub fn bus(iii: IIIClient) -> Resolve {
    Arc::new(move |reference: String| {
        let iii = iii.clone();
        Box::pin(async move {
            let answer = iii
                .call(CallRequest {
                    function_id: RESOLVE_ID.into(),
                    payload: json!({ "ref": reference }),
                    action: None,
                    timeout_ms: Some(RESOLVE_TIMEOUT_MS),
                })
                .await
                .map_err(|error| resolve_error(&reference, &error))?;
            match answer.get("value") {
                Some(Value::String(value)) if !value.is_empty() => Ok(value.clone()),
                _ => Err(GhError::new(
                    "token_failed",
                    format!("secrets::resolve answered {reference} without a value"),
                )),
            }
        })
    })
}

/// A failed `secrets::resolve`, as something an operator can act on. The
/// secrets worker's own message is not echoed.
pub fn resolve_error(reference: &str, error: &Error) -> GhError {
    let worker = crate::worker_name();
    match error {
        Error::Remote { code, message, .. } => {
            let says = |wanted: &str| code.eq_ignore_ascii_case(wanted) || message.contains(wanted);
            if says("SECRET_NOT_FOUND") {
                GhError::new(
                    "token_not_found",
                    format!(
                        "{reference}, the github configuration's token, is not in the secret \
                         store; store it with secrets::set"
                    ),
                )
            } else if says("SECRET_FORBIDDEN") {
                GhError::new(
                    "token_forbidden",
                    format!(
                        "{reference}, the github configuration's token, does not list `{worker}` \
                         among its consumers; add it with secrets::access"
                    ),
                )
            } else if says("INVALID_REFERENCE") {
                GhError::new(
                    "invalid_token_reference",
                    format!("the secrets worker refused {reference} as a reference"),
                )
            } else if code.eq_ignore_ascii_case("function_not_found") {
                GhError::new(
                    "token_unavailable",
                    format!(
                        "the github configuration's token is {reference}, and no secrets worker \
                         is running to resolve it"
                    ),
                )
            } else {
                GhError::new(
                    "token_failed",
                    format!("the secrets worker could not resolve {reference} ({code})"),
                )
            }
        }
        Error::Timeout | Error::NotConnected | Error::WebSocket(_) => GhError::new(
            "token_unavailable",
            format!("the secrets worker did not answer for {reference}"),
        ),
        _ => GhError::new("token_failed", format!("resolving {reference} failed")),
    }
}

/// The `secrets::on-changed` event, as observed with its output captured. It
/// never carries a value; other fields are ignored.
#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct SecretChangedObserved {
    #[serde(default)]
    pub output: Option<SecretChanged>,
}

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
pub struct SecretChanged {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct SecretChangedResponse {
    pub ok: bool,
}

/// The reference a change event names: its `ref`, or a vault `name`.
pub fn changed_reference(event: &SecretChanged) -> Option<String> {
    match (&event.reference, &event.name) {
        (Some(changed), _) => reference(changed).and_then(Result::ok),
        (None, Some(name)) => reference(&format!("secret://{name}")).and_then(Result::ok),
        (None, None) => None,
    }
}

static INSTALLED: OnceLock<Arc<Tokens>> = OnceLock::new();

/// Resolve references through the `secrets` worker on `iii` for every `gh`
/// run in this process, and drop a cached one when the secrets worker reports
/// a change. Called once at start; later calls are ignored. While the secrets
/// worker is absent the observer stays pending, and the TTLs bound staleness.
pub fn install(iii: &IIIClient) {
    let tokens = Arc::new(Tokens::new(bus(iii.clone())));
    if INSTALLED.set(tokens.clone()).is_err() {
        return;
    }
    iii.register_function(
        ON_SECRET_CHANGE_ID,
        RegisterFunction::new_async(move |observed: SecretChangedObserved| {
            let tokens = tokens.clone();
            async move {
                let changed = observed.output.as_ref().and_then(changed_reference);
                if let Some(reference) = &changed {
                    tokens.evict(reference);
                }
                Ok::<_, Error>(SecretChangedResponse {
                    ok: changed.is_some(),
                })
            }
        })
        .description("Internal: drop a cached token after the secrets worker changed it.")
        .metadata(json!({ "internal": true })),
    );
    let _ = iii.observe(
        Source::function(ON_CHANGED_FN).capture([Capture::Output]),
        ON_SECRET_CHANGE_ID,
    );
}

/// The tokens [`install`] set up, or a resolver that reports no engine
/// connection (only before start, and in tests that do not install one).
pub fn installed() -> Arc<Tokens> {
    INSTALLED.get().cloned().unwrap_or_else(|| {
        Arc::new(Tokens::new(Arc::new(|reference: String| {
            Box::pin(async move {
                Err(GhError::new(
                    "token_unavailable",
                    format!("{reference} cannot be resolved before the worker is connected"),
                ))
            })
        })))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(answer: Result<&'static str, GhError>) -> Resolve {
        Arc::new(move |_reference: String| {
            let answer = answer.clone().map(str::to_string);
            Box::pin(async move { answer })
        })
    }

    #[test]
    fn references_are_secret_or_env_with_a_valid_name() {
        assert_eq!(
            reference("secret://GH_TOKEN").unwrap().unwrap(),
            "secret://GH_TOKEN"
        );
        assert_eq!(
            reference(" ENV://gh.token-1 ").unwrap().unwrap(),
            "env://gh.token-1"
        );
        assert!(reference("ghp_literal").is_none());
        assert!(reference("").is_none());
        for refused in [
            "vault://GH_TOKEN",
            "secret://",
            "secret://1X",
            "secret://a b",
        ] {
            assert_eq!(
                reference(refused).unwrap().unwrap_err().code,
                "invalid_token_reference",
                "{refused}"
            );
        }
    }

    #[tokio::test]
    async fn empty_is_ambient_and_a_literal_is_itself() {
        let never = Tokens::new(fixed(Err(GhError::new("token_unavailable", "not asked"))));
        assert_eq!(never.token("").await.unwrap(), Token::Ambient);
        assert_eq!(
            never.token("ghp_x").await.unwrap(),
            Token::Value("ghp_x".into())
        );
    }

    #[tokio::test]
    async fn a_reference_is_resolved_and_never_used_as_the_token() {
        let resolved = Tokens::new(fixed(Ok("gho_resolved")));
        assert_eq!(
            resolved.token("secret://GH_TOKEN").await.unwrap(),
            Token::Value("gho_resolved".into())
        );
        let missing = Tokens::new(fixed(Err(GhError::new("token_not_found", "missing"))));
        assert_eq!(
            missing.token("secret://GH_TOKEN").await.unwrap_err().code,
            "token_not_found"
        );
        assert_eq!(
            resolved.token("vault://GH_TOKEN").await.unwrap_err().code,
            "invalid_token_reference"
        );
        let pasted = resolved.token("gh p_x://y").await.unwrap_err();
        assert!(!pasted.message.contains("gh p_x"), "{}", pasted.message);
    }

    #[test]
    fn secrets_errors_say_what_to_do_without_echoing_the_message() {
        let remote = |code: &str, message: &str| Error::Remote {
            code: code.into(),
            message: message.into(),
            stacktrace: None,
        };
        let forbidden = resolve_error(
            "secret://GH_TOKEN",
            &remote(
                "invocation_failed",
                "SECRET_FORBIDDEN: caller w-1 value=abc",
            ),
        );
        assert_eq!(forbidden.code, "token_forbidden");
        assert!(forbidden.message.contains("secrets::access"));
        assert!(!forbidden.message.contains("abc"));
        assert_eq!(
            resolve_error("secret://GH_TOKEN", &remote("SECRET_NOT_FOUND", "")).code,
            "token_not_found"
        );
        assert_eq!(
            resolve_error("secret://GH_TOKEN", &remote("function_not_found", "")).code,
            "token_unavailable"
        );
        assert_eq!(
            resolve_error("secret://GH_TOKEN", &Error::Timeout).code,
            "token_unavailable"
        );
        // Only a secrets worker that cannot be reached is an outage.
        assert_eq!(
            resolve_error("secret://GH_TOKEN", &remote("CALLER_LOOKUP_FAILED", "")).code,
            "token_failed"
        );
    }

    /// A resolver that answers from a script, counting the times it was asked.
    fn scripted(answers: Vec<Result<&'static str, GhError>>) -> (Resolve, Arc<Mutex<usize>>) {
        let asked = Arc::new(Mutex::new(0));
        let count = asked.clone();
        let resolve: Resolve = Arc::new(move |_reference: String| {
            let mut n = count.lock().unwrap();
            let answer = answers[(*n).min(answers.len() - 1)]
                .clone()
                .map(str::to_string);
            *n += 1;
            Box::pin(async move { answer })
        });
        (resolve, asked)
    }

    #[tokio::test]
    async fn a_resolved_token_is_kept_until_its_secret_changes() {
        let (resolve, asked) = scripted(vec![Ok("gho_first"), Ok("gho_second")]);
        let tokens = Tokens::new(resolve);
        let first = tokens.token("secret://GH_TOKEN").await.unwrap();
        let again = tokens.token("SECRET://GH_TOKEN").await.unwrap();
        assert_eq!(first, Token::Value("gho_first".into()));
        assert_eq!(again, first);
        assert_eq!(*asked.lock().unwrap(), 1);

        // The secrets worker reports a rotation, by reference or by vault name.
        for event in [
            SecretChanged {
                name: None,
                reference: Some("secret://GH_TOKEN".into()),
            },
            SecretChanged {
                name: Some("GH_TOKEN".into()),
                reference: None,
            },
        ] {
            tokens.evict(&changed_reference(&event).unwrap());
        }
        assert_eq!(
            tokens.token("secret://GH_TOKEN").await.unwrap(),
            Token::Value("gho_second".into())
        );
        assert_eq!(*asked.lock().unwrap(), 2);
    }

    #[tokio::test]
    async fn an_outage_keeps_the_last_token_and_a_refusal_does_not() {
        let (resolve, asked) = scripted(vec![
            Ok("gho_first"),
            Err(GhError::new("token_unavailable", "down")),
            Err(GhError::new("token_failed", "vault error")),
        ]);
        // Every value is due again at once, so each call asks the secrets worker.
        let tokens = Tokens::with_ttls(resolve, Duration::ZERO, Duration::ZERO);
        let first = tokens.token("secret://GH_TOKEN").await.unwrap();
        let during_outage = tokens.token("secret://GH_TOKEN").await.unwrap();
        let refused = tokens.token("secret://GH_TOKEN").await.unwrap_err();
        assert_eq!(first, Token::Value("gho_first".into()));
        assert_eq!(during_outage, first);
        assert_eq!(refused.code, "token_failed");
        assert_eq!(*asked.lock().unwrap(), 3);
    }

    #[tokio::test]
    async fn a_change_during_a_read_does_not_put_the_old_value_back() {
        // The secret changes while the first read is under way: its answer is
        // used once and not kept.
        let tokens = Arc::new_cyclic(|weak: &std::sync::Weak<Tokens>| {
            let weak = weak.clone();
            let asked = Arc::new(Mutex::new(0));
            Tokens::new(Arc::new(move |reference: String| {
                let weak = weak.clone();
                let n = {
                    let mut n = asked.lock().unwrap();
                    *n += 1;
                    *n
                };
                Box::pin(async move {
                    if n == 1
                        && let Some(tokens) = weak.upgrade()
                    {
                        tokens.evict(&reference);
                    }
                    Ok(format!("gho_{n}"))
                })
            }))
        });
        assert_eq!(
            tokens.token("secret://GH_TOKEN").await.unwrap(),
            Token::Value("gho_1".into())
        );
        assert_eq!(
            tokens.token("secret://GH_TOKEN").await.unwrap(),
            Token::Value("gho_2".into())
        );
    }

    #[test]
    fn a_resolved_token_is_redacted_in_debug() {
        assert_eq!(
            format!("{:?}", Token::Value("gho_secret".into())),
            "Value([REDACTED])"
        );
    }
}
