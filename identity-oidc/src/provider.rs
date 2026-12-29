//! The provider's public keys: fetched from its own description of itself
//! (OpenID Connect Discovery), kept for an hour, fetched again when a token
//! names a key that isn't among them.
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::RwLock;
use std::time::{Duration, SystemTime};

use openidconnect::core::{CoreJsonWebKeySet, CoreProviderMetadata};
use openidconnect::url::{Host, Url};
use openidconnect::{HttpRequest, HttpResponse, IssuerUrl, http};
use tokio::sync::Mutex;

use crate::config::may_fetch;
use crate::error::{OidcError, codes};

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

/// `at`: the addresses of one host that were looked at before, so that the
/// request goes to none that wasn't.
fn client(at: Option<(&str, &[SocketAddr])>) -> reqwest::Result<reqwest::Client> {
    let mut client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("iii-identity-oidc");
    if let Some((host, addresses)) = at {
        client = client.no_proxy().resolve_to_addrs(host, addresses);
    }
    client.build()
}

impl Provider {
    pub fn new() -> anyhow::Result<Self> {
        Self::with_pause(PAUSE)
    }

    /// For tests, which can't wait that long.
    pub fn with_pause(pause: Duration) -> anyhow::Result<Self> {
        let http = client(None)?;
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
    /// was just checked with. The second answer: these are newer, so a key that
    /// isn't among them isn't the provider's.
    ///
    /// Only who needs new keys waits for the provider. Otherwise one made-up
    /// token could hold up everybody else's sign-in.
    pub async fn keys(
        &self,
        issuer: &str,
        renew: bool,
    ) -> Result<(CoreJsonWebKeySet, bool), OidcError> {
        let before = self.kept(issuer);
        if let Some(kept) = &before
            && !renew
            && within(kept.at, FRESH)
        {
            return Ok((kept.keys.clone(), false));
        }
        let mut asking = self.asking.lock().await;
        let mut kept = self.kept(issuer);
        // Somebody else may have fetched them while this one waited. That can have
        // begun a moment before this token came: then a key that is brand-new
        // gets one no, and the next try is right.
        let mut newer = kept.as_ref().map(|kept| kept.at) != before.as_ref().map(|kept| kept.at);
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
                    newer = true;
                    *self.kept.write().unwrap_or_else(|held| held.into_inner()) = Some(fetched);
                }
                Err(why) => tracing::warn!(issuer, why, "the provider's keys could not be fetched"),
            }
        }
        match kept {
            Some(kept) if within(kept.at, USABLE) => Ok((kept.keys, newer)),
            _ => Err(OidcError::new(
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
        let own = url.url().host().map(|host| host.to_owned());
        tokio::task::spawn_blocking(move || {
            let get = |request: HttpRequest| runtime.block_on(get(&http, own.as_ref(), request));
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

/// Whether anybody on the internet can have this address: not this computer,
/// its network, or a cloud's metadata service.
fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                || a >= 224
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..20).contains(&b))
                || (a == 192 && b == 0))
        }
        // Only what is given out for the internet. Addresses that wrap an IPv4
        // one (NAT64, 6to4) could lead back inside.
        IpAddr::V6(v6) => {
            let first = v6.segments()[0];
            (0x2000..0x4000).contains(&first)
                && first != 0x2002
                && !(first == 0x2001 && v6.segments()[1] < 0x200)
                && !(first == 0x2001 && v6.segments()[1] == 0xdb8)
        }
    }
}

/// The addresses of a host that the provider named and not the person who set
/// this up, if all of them are public.
async fn public_addresses(url: &Url) -> Result<Vec<SocketAddr>, Fetch> {
    let port = url.port_or_known_default().unwrap_or(443);
    let found: Vec<SocketAddr> = match url.host() {
        Some(Host::Ipv4(v4)) => vec![(v4, port).into()],
        Some(Host::Ipv6(v6)) => vec![(v6, port).into()],
        Some(Host::Domain(name)) => {
            tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((name, port)))
                .await
                .map_err(|_| Fetch(format!("{url}: its address could not be found in time")))?
                .map_err(|error| Fetch(format!("{url}: {error}")))?
                .collect()
        }
        None => Vec::new(),
    };
    if found.is_empty() || !found.iter().all(|at| is_public(at.ip())) {
        return Err(Fetch(format!(
            "{url} leads into a private network, and only the issuer you set may do that"
        )));
    }
    Ok(found)
}

/// One request, without redirects, with a limit on time and size. The address
/// of the keys comes from the provider: it is held to the issuer's rule, and
/// on another host than the issuer's (`own`) it has to be a public one.
async fn get(
    client: &reqwest::Client,
    own: Option<&Host<String>>,
    request: HttpRequest,
) -> Result<HttpResponse, Fetch> {
    let failed = |error: reqwest::Error| Fetch(chain(&error));
    let url = request.uri().to_string();
    let Some(parsed) = Url::parse(&url).ok().filter(may_fetch) else {
        return Err(Fetch(format!("{url} is not an https:// address")));
    };
    let mut client = client.clone();
    if parsed.host().map(|host| host.to_owned()).as_ref() != own {
        let addresses = public_addresses(&parsed).await?;
        let host = parsed.host_str().unwrap_or_default();
        client = self::client(Some((host, &addresses))).map_err(failed)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_private_address_is_not_public() {
        let public = |at: &str| is_public(at.parse().unwrap());
        for yes in [
            "93.184.215.14",
            "8.8.8.8",
            "2606:4700::1111",
            "2001:4860:4860::8888",
        ] {
            assert!(public(yes), "{yes}");
        }
        for no in [
            "127.0.0.1",
            "10.0.0.7",
            "172.16.0.1",
            "192.168.1.4",
            "169.254.169.254",
            "100.100.100.200",
            "0.0.0.0",
            "224.0.0.1",
            "::1",
            "::",
            "fe80::1",
            "fd00::1",
            "::ffff:10.0.0.7",
            "64:ff9b::a00:7",
            "2002:a00:7::1",
        ] {
            assert!(!public(no), "{no}");
        }
    }

    #[tokio::test]
    async fn the_provider_cannot_send_this_worker_inside() {
        for inside in [
            "https://169.254.169.254/keys",
            "https://[::1]/keys",
            "https://localhost/keys",
        ] {
            let error = public_addresses(&Url::parse(inside).unwrap()).await;
            assert!(error.unwrap_err().0.contains("private network"), "{inside}");
        }
    }
}
