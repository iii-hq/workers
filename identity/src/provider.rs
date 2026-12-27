//! The provider's public keys: fetched from its own description of itself
//! (OpenID Connect Discovery), kept for an hour, fetched again when a token
//! names a key that isn't among them.
use std::fmt;
use std::sync::RwLock;
use std::time::{Duration, SystemTime};

use openidconnect::core::{CoreJsonWebKeySet, CoreProviderMetadata};
use openidconnect::url::Url;
use openidconnect::{HttpRequest, HttpResponse, IssuerUrl, http};
use tokio::sync::Mutex;

use crate::config::may_fetch;
use crate::error::{IdentityError, codes};

/// Keys older than this are fetched again before they are used.
const FRESH: Duration = Duration::from_secs(3600);
/// Keys that could not be fetched again are used until they are this old. A
/// key the provider took back must stop working here too.
const USABLE: Duration = Duration::from_secs(6 * 3600);
/// The shortest time between two fetches, so that made-up tokens can't have
/// this worker ask the provider all the time.
const PAUSE: Duration = Duration::from_secs(30);
/// For each of the two requests.
const TIMEOUT: Duration = Duration::from_secs(4);
const MAX_BODY: usize = 1024 * 1024;

pub struct Provider {
    http: reqwest::Client,
    pause: Duration,
    kept: RwLock<Option<Kept>>,
    /// One fetch at a time: the issuer asked last, and when.
    asking: Mutex<Option<(String, SystemTime)>>,
}

#[derive(Clone)]
struct Kept {
    issuer: String,
    at: SystemTime,
    keys: CoreJsonWebKeySet,
}

/// Whether `at` is less than `span` ago. A clock set back makes it old.
fn within(at: SystemTime, span: Duration) -> bool {
    SystemTime::now()
        .duration_since(at)
        .is_ok_and(|age| age < span)
}

impl Provider {
    pub fn new() -> anyhow::Result<Self> {
        Self::with_pause(PAUSE)
    }

    /// For tests, which can't wait that long.
    pub fn with_pause(pause: Duration) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("iii-identity")
            .build()?;
        Ok(Self {
            http,
            pause,
            kept: RwLock::default(),
            asking: Mutex::default(),
        })
    }

    fn kept(&self, issuer: &str) -> Option<Kept> {
        self.kept
            .read()
            .unwrap_or_else(|held| held.into_inner())
            .clone()
            .filter(|kept| kept.issuer == issuer)
    }

    /// The keys of `issuer`. `renew` asks for newer ones than those a token
    /// was just checked with.
    ///
    /// Only who needs new keys waits for the provider. Otherwise one made-up
    /// token could hold up everybody else's sign-in.
    pub async fn keys(
        &self,
        issuer: &str,
        renew: bool,
    ) -> Result<CoreJsonWebKeySet, IdentityError> {
        let before = self.kept(issuer);
        if let Some(kept) = &before
            && !renew
            && within(kept.at, FRESH)
        {
            return Ok(kept.keys.clone());
        }
        let mut asking = self.asking.lock().await;
        let mut kept = self.kept(issuer);
        // Somebody else may have fetched them while this one waited.
        let newer = kept.as_ref().map(|kept| kept.at) != before.as_ref().map(|kept| kept.at);
        let paused = asking
            .as_ref()
            .is_some_and(|(asked, at)| asked == issuer && within(*at, self.pause));
        if !newer && !paused {
            *asking = Some((issuer.to_owned(), SystemTime::now()));
            match self.fetch(issuer).await {
                Ok(keys) => {
                    let fetched = Kept {
                        issuer: issuer.to_owned(),
                        at: SystemTime::now(),
                        keys,
                    };
                    kept = Some(fetched.clone());
                    *self.kept.write().unwrap_or_else(|held| held.into_inner()) = Some(fetched);
                }
                Err(why) => tracing::warn!(issuer, why, "the provider's keys could not be fetched"),
            }
        }
        match kept {
            Some(kept) if within(kept.at, USABLE) => Ok(kept.keys),
            _ => Err(IdentityError::new(
                codes::PROVIDER_UNAVAILABLE,
                "the sign-in provider cannot be reached; try again in a minute",
            )),
        }
    }

    /// The library asks in its blocking form, on a thread of its own. Its other
    /// form gives a future that can't move between threads together with what
    /// this worker borrows.
    async fn fetch(&self, issuer: &str) -> Result<CoreJsonWebKeySet, String> {
        let url = IssuerUrl::new(issuer.to_owned()).map_err(|error| error.to_string())?;
        let http = self.http.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let get = |request: HttpRequest| runtime.block_on(get(&http, request));
            // Refuses a description that names another issuer.
            CoreProviderMetadata::discover(&url, &get)
                .map(|metadata| metadata.jwks().clone())
                .map_err(|error| chain(&error))
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

/// The whole reason: the library's own message leaves out what is below it.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut below = error.source();
    while let Some(error) = below {
        text = format!("{text}: {error}");
        below = error.source();
    }
    text
}

#[derive(Debug)]
struct Fetch(String);
impl fmt::Display for Fetch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Fetch {}

/// One request, without redirects, with a limit on time and size. The address
/// of the keys comes from the provider, so it is held to the issuer's rule.
async fn get(client: &reqwest::Client, request: HttpRequest) -> Result<HttpResponse, Fetch> {
    let failed = |error: reqwest::Error| Fetch(chain(&error));
    let url = request.uri().to_string();
    if !Url::parse(&url).is_ok_and(|url| may_fetch(&url)) {
        return Err(Fetch(format!("{url} is not an https:// address")));
    }
    let request = reqwest::Request::try_from(request).map_err(failed)?;
    let mut answer = client.execute(request).await.map_err(failed)?;
    let mut body = Vec::new();
    while let Some(chunk) = answer.chunk().await.map_err(failed)? {
        if body.len() + chunk.len() > MAX_BODY {
            return Err(Fetch(format!("{url} answered with more than 1 MiB")));
        }
        body.extend_from_slice(&chunk);
    }
    let mut response = http::Response::new(body);
    *response.status_mut() = answer.status();
    *response.headers_mut() = answer.headers().clone();
    Ok(response)
}
