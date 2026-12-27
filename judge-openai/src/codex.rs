//! `auth: codex`: the bearer is the ChatGPT-login access token that
//! provider-openai-codex hands out through `provider::openai-codex::auth::token`.
//! This worker stores no token: each call asks for the current one,
//! and a 401 forces one refresh at most every five minutes, worker-wide.
use iii_sdk::{CallRequest, IIIClient, errors::Error};
use serde_json::{Value, json};
use std::{future::Future, pin::Pin, sync::Arc, time::Duration};
use tokio::{sync::Mutex, time::Instant};

const TOKEN_ID: &str = "provider::openai-codex::auth::token";
const TOKEN_TIMEOUT_MS: u64 = 10_000;
const FORCE_INTERVAL: Duration = Duration::from_secs(300);
pub const NOT_SIGNED_IN: &str =
    "not signed in to Codex; sign in with ChatGPT in the provider-openai-codex settings";

type FetchFuture = Pin<Box<dyn Future<Output = Result<Option<String>, String>> + Send>>;
/// One token request: the argument is the token OpenAI rejected, `Ok(None)` means
/// signed out, `Err` is the operator-facing reason.
pub type Fetch = Arc<dyn Fn(Option<String>) -> FetchFuture + Send + Sync>;

/// [`Fetch`] over the bus; provider-openai-codex checks the engine-stamped caller.
pub fn bus_fetch(iii: IIIClient) -> Fetch {
    Arc::new(move |rejected: Option<String>| {
        let iii = iii.clone();
        Box::pin(async move {
            let payload = match rejected {
                Some(rejected_token) => json!({ "rejected_token": rejected_token }),
                None => json!({}),
            };
            let response = iii
                .call(CallRequest {
                    function_id: TOKEN_ID.into(),
                    payload,
                    action: None,
                    timeout_ms: Some(TOKEN_TIMEOUT_MS),
                })
                .await
                .map_err(|error| describe(&error))?;
            match response {
                Value::Object(mut fields) => match fields.remove("access_token") {
                    Some(Value::String(token)) => Ok(Some(token)),
                    Some(Value::Null) => Ok(None),
                    _ => Err(unreadable("malformed_response")),
                },
                _ => Err(unreadable("malformed_response")),
            }
        })
    })
}

/// The fix for a failed token request, by code only: remote messages are not echoed.
fn describe(error: &Error) -> String {
    match error {
        Error::Remote { code, .. } => match code.as_str() {
            "function_not_found" => "provider-openai-codex is not running, or older than the version with auth::token; start or upgrade it, or set auth: api_key".into(),
            "provider/auth_expired" => "the Codex session expired; sign in with ChatGPT again".into(),
            "provider/account_changed" => "the Codex account changed; send the request again".into(),
            "provider/forbidden" => "provider-openai-codex refused judge-openai (different namespace?)".into(),
            code => unreadable(code.strip_prefix("provider/").unwrap_or(code)),
        },
        Error::Timeout => unreadable("timeout"),
        _ => unreadable("invocation_failed"),
    }
}

fn unreadable(code: &str) -> String {
    format!("could not read the Codex session ({code}); retry")
}

/// Worker-wide Codex credential: `latest.token` is the bearer every HTTP attempt sends.
pub struct CodexSource {
    fetch: Fetch,
    latest: std::sync::Mutex<Latest>,
    /// Held across a forced fetch so concurrent 401s wait and reuse its result.
    forced_at: Mutex<Option<Instant>>,
}
#[derive(Default)]
struct Latest {
    token: Option<Arc<str>>,
    /// The token a renewal put `token` in place of; `None` when a lookup found
    /// it, which may be another person's.
    replaces: Option<Arc<str>>,
    /// Bumped by each forced refresh, so a lookup that started earlier cannot
    /// put back the token that refresh replaced.
    renewals: u64,
}
impl std::fmt::Debug for CodexSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CodexSource([REDACTED])")
    }
}
impl CodexSource {
    pub fn new(fetch: Fetch) -> Self {
        Self {
            fetch,
            latest: Default::default(),
            forced_at: Mutex::default(),
        }
    }

    /// Ask for the current token; once per call, nothing cached across calls.
    pub async fn current(&self) -> Result<(), String> {
        let renewals = self.lock().renewals;
        let token = self.get(None).await?;
        let mut latest = self.lock();
        if latest.renewals == renewals && latest.token.as_ref() != Some(&token) {
            latest.token = Some(token);
            latest.replaces = None;
        }
        Ok(())
    }

    pub fn latest(&self) -> Option<Arc<str>> {
        self.lock().token.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Latest> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A token to retry with after OpenAI rejected `rejected`: one a sibling call
    /// already renewed, else a forced refresh at most once per [`FORCE_INTERVAL`].
    /// `Ok(None)` when there is nothing new to try. Never another person's:
    /// the provider refuses that, so one a lookup found is asked for again.
    pub async fn renew(&self, rejected: &str) -> Result<Option<Arc<str>>, String> {
        let mut forced_at = self.forced_at.lock().await;
        let (latest, replaces) = {
            let latest = self.lock();
            (latest.token.clone(), latest.replaces.clone())
        };
        if latest.as_deref() != Some(rejected) {
            if replaces.as_deref() == Some(rejected) {
                return Ok(latest);
            }
        } else if forced_at.is_some_and(|at| at.elapsed() < FORCE_INTERVAL) {
            return Ok(None);
        } else {
            *forced_at = Some(Instant::now());
        }
        let token = self.get(Some(rejected.to_owned())).await?;
        let mut latest = self.lock();
        latest.token = Some(token.clone());
        latest.replaces = Some(rejected.into());
        latest.renewals += 1;
        Ok((*token != *rejected).then_some(token))
    }

    async fn get(&self, rejected: Option<String>) -> Result<Arc<str>, String> {
        let token: Arc<str> = (self.fetch)(rejected)
            .await?
            .filter(|token| !token.trim().is_empty())
            .ok_or_else(|| NOT_SIGNED_IN.to_owned())?
            .into();
        Ok(token)
    }
}
