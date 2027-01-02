//! The way to Atlassian: which address a token is for, and every request with it.
//!
//! Atlassian has two kinds of API token. One without scopes works at the site's own address, one with scopes only at
//! the gateway, under the site's cloud id. Nothing tells them apart but trying, so each is tried once and the result
//! kept. A token that both refuse rests until it or the settings change: Jira locks an account after several failed
//! sign-ins.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, RETRY_AFTER};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::sync::Mutex as Turn;
use tokio::time::Instant;
use url::Url;

use crate::config::Site;
use crate::error::{Failure, Res, codes};
use crate::secret::Secret;
use crate::vault::Vault;

const GATEWAY: &str = "https://api.atlassian.com";
/// What the gateway says to a token with scopes that lacks the one for a request. Atlassian doesn't document it; it is
/// quoted in <https://community.developer.atlassian.com/t/how-to-solve-unauthorized-scope-does-not-match/81389> and
/// <https://jira.atlassian.com/browse/JRACLOUD-94547>.
const SCOPE_WORDS: &str = "scope does not match";
/// The largest answer that is read.
const MOST_BYTES: usize = 16 * 1024 * 1024;
/// Who the token belongs to. Every token without scopes may ask.
const MYSELF: [&str; 4] = ["rest", "api", "3", "myself"];

/// Where Atlassian is. Another place is for tests: no setting leads there.
#[derive(Clone)]
pub struct Places {
    elsewhere: Option<Url>,
}

impl Places {
    pub fn atlassian() -> Self {
        Self { elsewhere: None }
    }

    /// `<base>/<host>` stands for a site and `<base>/gateway` for the gateway.
    #[doc(hidden)]
    pub fn standing_in(base: Url) -> Self {
        Self {
            elsewhere: Some(base),
        }
    }

    fn site(&self, host: &str) -> Url {
        match &self.elsewhere {
            Some(base) => under(base.clone(), &[host]),
            None => Url::parse(&format!("https://{host}")).expect("a checked host name"),
        }
    }

    fn gateway(&self) -> Url {
        match &self.elsewhere {
            Some(base) => under(base.clone(), &["gateway"]),
            None => Url::parse(GATEWAY).expect("a fixed address"),
        }
    }
}

/// `base` with more parts to its path. Each is encoded, so none can lead anywhere else.
fn under(mut base: Url, parts: &[&str]) -> Url {
    base.path_segments_mut()
        .expect("an address with a path")
        .pop_if_empty()
        .extend(parts);
    base
}

/// The address a token works at.
#[derive(Clone, Debug, PartialEq)]
pub enum Door {
    /// The site's own: a token without scopes.
    Site,
    /// The gateway's, with the site's cloud id: a token with scopes.
    Gateway(String),
}

/// How long things take.
#[derive(Clone, Copy)]
pub struct Timing {
    /// For one request.
    pub request: Duration,
    /// How long a token rests after Jira asked for a CAPTCHA. The person solves it in a browser, and nobody tells this
    /// worker.
    pub locked: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            request: Duration::from_secs(20),
            locked: Duration::from_secs(30 * 60),
        }
    }
}

/// What is known of a site's token. In memory only: after a restart the next call tries it again, and nothing else ever
/// does.
#[derive(Clone)]
struct Known {
    /// Stands for the site, the account and the token.
    of: [u8; 32],
    /// A refusal stands until `of` is another, or until `until`.
    door: Result<Door, Failure>,
    until: Option<Instant>,
}

/// A read. `path` is made here part by part, never taken from an answer.
pub struct Get<'a> {
    pub path: &'a [&'a str],
    pub query: &'a [(&'a str, &'a str)],
}

/// A change. It is sent once and never again by itself.
pub struct Change<'a> {
    pub method: Method,
    pub path: &'a [&'a str],
    pub body: &'a Value,
}

pub struct Atlassian {
    http: reqwest::Client,
    places: Places,
    vault: Arc<dyn Vault>,
    timing: Timing,
    /// One turn for each site: whoever comes while its token is tried waits for the result.
    known: Mutex<HashMap<String, Arc<Turn<Option<Known>>>>>,
}

impl Atlassian {
    pub fn new(vault: Arc<dyn Vault>, places: Places, timing: Timing) -> Self {
        Self {
            http: reqwest::Client::builder()
                // A redirect would take the token along.
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timing.request)
                .build()
                .expect("the HTTP client builds"),
            places,
            vault,
            timing,
            known: Mutex::default(),
        }
    }

    /// Reads `get` at `site`.
    pub async fn get(&self, site: &Site, get: Get<'_>) -> Res<Value> {
        let token = self.vault.read(&site.token).await?;
        let door = self.door(site, &token).await?;
        let url = self.address(site, &door, get.path);
        let answer = self.send(site, Some(&token), url, get.query).await?;
        if let Some(refusal) = answer.refuses_the_token() {
            self.rest(site, &token, &refusal).await;
            return Err(refusal);
        }
        answer.json(&site.email)
    }

    /// Makes `change` at `site`. Null when Jira has nothing to say to it.
    pub async fn change(&self, site: &Site, change: Change<'_>) -> Res<Value> {
        let token = self.vault.read(&site.token).await?;
        let door = self.door(site, &token).await?;
        let url = self.address(site, &door, change.path);
        let what = Some((change.method, change.body));
        let answer = self.request(site, Some(&token), url, &[], what).await?;
        if let Some(refusal) = answer.refuses_the_token() {
            self.rest(site, &token, &refusal).await;
            return Err(refusal);
        }
        if answer.status.is_success() {
            return match answer.body.is_empty() {
                true => Ok(Value::Null),
                false => answer
                    .json(&site.email)
                    .map_err(|_| Failure::outcome_unknown()),
            };
        }
        if answer.status.is_server_error() || answer.status == StatusCode::REQUEST_TIMEOUT {
            return Err(Failure::outcome_unknown());
        }
        Err(answer.failure(&site.email))
    }

    /// Whether the token works right now, and where.
    pub async fn check(&self, site: &Site) -> Res<Door> {
        let get = Get {
            path: &MYSELF,
            query: &[],
        };
        match self.get(site, get).await {
            // It is let in, and may do other things.
            Ok(_) => {}
            Err(failure) if failure.code == codes::SCOPE_MISSING => {}
            Err(failure) => return Err(failure),
        }
        let token = self.vault.read(&site.token).await?;
        self.door(site, &token).await
    }

    fn address(&self, site: &Site, door: &Door, path: &[&str]) -> Url {
        let base = match door {
            Door::Site => self.places.site(&site.host),
            Door::Gateway(cloud_id) => under(self.places.gateway(), &["ex", "jira", cloud_id]),
        };
        under(base, path)
    }

    fn turn(&self, site: &Site) -> Arc<Turn<Option<Known>>> {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        known.entry(site.name.clone()).or_default().clone()
    }

    /// Where this token works: known, or found out now.
    async fn door(&self, site: &Site, token: &Secret) -> Res<Door> {
        let turn = self.turn(site);
        let mut known = turn.lock().await;
        let of = digest(site, token);
        let still_holds = |known: &&Known| {
            known.of == of && known.until.is_none_or(|until| Instant::now() < until)
        };
        if let Some(known) = known.as_ref().filter(still_holds) {
            return known.door.clone();
        }
        let door = self.find(site, token).await;
        let is_settled = match &door {
            Ok(_) => true,
            Err(failure) => is_final(failure),
        };
        // No answer says nothing about the token, so the next call tries again.
        *known = is_settled.then(|| self.settled(of, door.clone()));
        door
    }

    fn settled(&self, of: [u8; 32], door: Result<Door, Failure>) -> Known {
        let is_locked = matches!(&door, Err(failure) if failure.code == codes::ACCOUNT_LOCKED);
        Known {
            of,
            door,
            until: is_locked.then(|| Instant::now() + self.timing.locked),
        }
    }

    /// Tries the site, and the gateway only after a clear no.
    async fn find(&self, site: &Site, token: &Secret) -> Res<Door> {
        let url = self.address(site, &Door::Site, &MYSELF);
        let answer = self.send(site, Some(token), url, &[]).await?;
        match answer.refuses_the_token() {
            None if answer.status == StatusCode::OK => {
                answer.json(&site.email)?;
                return Ok(Door::Site);
            }
            None => return Err(answer.failure(&site.email)),
            Some(refusal) if refusal.code == codes::ACCOUNT_LOCKED => return Err(refusal),
            Some(_) => {}
        }
        let door = Door::Gateway(self.cloud_id(site).await?);
        let url = self.address(site, &door, &MYSELF);
        let answer = self.send(site, Some(token), url, &[]).await?;
        match answer.refuses_the_token() {
            Some(refusal) => Err(refusal),
            None if answer.status == StatusCode::OK || answer.lacks_a_scope() => Ok(door),
            None => Err(answer.failure(&site.email)),
        }
    }

    /// The site's id at the gateway. Everybody may ask for it, so the token stays here.
    async fn cloud_id(&self, site: &Site) -> Res<String> {
        let url = under(self.places.site(&site.host), &["_edge", "tenant_info"]);
        let answer = self.send(site, None, url, &[]).await?;
        if answer.status != StatusCode::OK {
            return Err(answer.failure(&site.email));
        }
        let info = answer.json(&site.email)?;
        info["cloudId"]
            .as_str()
            .filter(|id| is_uuid(id))
            .map(str::to_ascii_lowercase)
            .ok_or_else(|| Failure::unreadable("there is no Atlassian site at this address"))
    }

    /// From now on this token isn't tried any more, or not for a while. A late answer to an older token says nothing
    /// about the one in use now.
    async fn rest(&self, site: &Site, token: &Secret, refusal: &Failure) {
        let (turn, of) = (self.turn(site), digest(site, token));
        let mut known = turn.lock().await;
        if known.as_ref().is_none_or(|known| known.of == of) {
            *known = Some(self.settled(of, Err(refusal.clone())));
        }
    }

    async fn send(
        &self,
        site: &Site,
        token: Option<&Secret>,
        url: Url,
        query: &[(&str, &str)],
    ) -> Res<Answer> {
        self.request(site, token, url, query, None).await
    }

    /// The only place a token leaves this worker.
    async fn request(
        &self,
        site: &Site,
        token: Option<&Secret>,
        mut url: Url,
        query: &[(&str, &str)],
        change: Option<(Method, &Value)>,
    ) -> Res<Answer> {
        // reqwest's own errors carry the address. A change that never got there wasn't made.
        let is_change = change.is_some();
        let lost = |error: reqwest::Error| match is_change && !error.is_connect() {
            true => Failure::outcome_unknown(),
            false => Failure::unreachable(),
        };
        let at_gateway = url.as_str().starts_with(self.places.gateway().as_str());
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        let method = change
            .as_ref()
            .map_or(Method::GET, |(method, _)| method.clone());
        let mut request = self
            .http
            .request(method, url)
            .header(ACCEPT, "application/json");
        if let Some((_, body)) = change {
            request = request
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        if let Some(token) = token {
            let pair = BASE64.encode(format!("{}:{}", site.email, token.expose()));
            let mut value = reqwest::header::HeaderValue::from_str(&format!("Basic {pair}"))
                .map_err(|_| Failure::unreachable())?;
            value.set_sensitive(true);
            request = request.header(AUTHORIZATION, value);
        }
        let mut response = request.send().await.map_err(lost)?;
        let mut answer = Answer {
            status: response.status(),
            headers: response.headers().clone(),
            body: Vec::new(),
            at_gateway,
        };
        // Said in a header alone, before anything was looked at. So it holds even if the rest doesn't arrive.
        if answer.says_locked() {
            return Ok(answer);
        }
        while let Some(chunk) = response.chunk().await.map_err(lost)? {
            if answer.body.len() + chunk.len() > MOST_BYTES {
                return Err(match is_change {
                    true => Failure::outcome_unknown(),
                    false => Failure::unreadable("Atlassian's answer is too large"),
                });
            }
            answer.body.extend_from_slice(&chunk);
        }
        Ok(answer)
    }
}

/// Whether a failure is about the token itself, so that trying again changes nothing.
fn is_final(failure: &Failure) -> bool {
    matches!(failure.code, codes::TOKEN_REFUSED | codes::ACCOUNT_LOCKED)
}

fn digest(site: &Site, token: &Secret) -> [u8; 32] {
    let mut hash = Sha256::new();
    for part in [&site.host, &site.email, token.expose()] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().into()
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// What came back. No `Debug`: it may be somebody's issue.
struct Answer {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
    at_gateway: bool,
}

impl Answer {
    /// A no to the token itself, and not to what was asked. Whatever the status is: with a bad token Jira Cloud answers
    /// some reads as if nobody were signed in, a search with 200 and an empty list, and says so in a header alone
    /// (<https://jira.atlassian.com/browse/JRACLOUD-82932>).
    fn refuses_the_token(&self) -> Option<Failure> {
        if self.says_locked() {
            return Some(Failure::locked());
        }
        let reason = self.header("x-seraph-loginreason");
        let is_no = self.status == StatusCode::UNAUTHORIZED && !self.lacks_a_scope();
        (is_no || reason.contains("AUTHENTICATED_FAILED")).then(Failure::token_refused)
    }

    /// "AUTHENTICATION_DENIED": rejected without a look at the token, as after a CAPTCHA was asked for
    /// (<https://developer.atlassian.com/cloud/jira/platform/basic-auth-for-rest-apis/>).
    fn says_locked(&self) -> bool {
        let reason = self.header("x-authentication-denied-reason");
        reason.contains("CAPTCHA")
            || self
                .header("x-seraph-loginreason")
                .contains("AUTHENTICATION_DENIED")
    }

    fn header(&self, name: &str) -> &str {
        let value = self.headers.get(name);
        value
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
    }

    /// Only the gateway knows scopes. The same words from a site are a no like any other.
    fn lacks_a_scope(&self) -> bool {
        let is_no = matches!(
            self.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        );
        self.at_gateway && is_no && String::from_utf8_lossy(&self.body).contains(SCOPE_WORDS)
    }

    fn is_json(&self) -> bool {
        let kind = self.headers.get(CONTENT_TYPE);
        kind.and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.to_ascii_lowercase().contains("json"))
    }

    fn json(&self, email: &str) -> Res<Value> {
        if !self.status.is_success() {
            return Err(self.failure(email));
        }
        if !self.is_json() {
            return Err(Failure::unreadable(
                "Atlassian answered with a page for a browser, not with data: the site may ask for a sign-in of its own, or be paused",
            ));
        }
        serde_json::from_slice(&self.body)
            .map_err(|_| Failure::unreadable("Atlassian's answer could not be read"))
    }

    /// Why it is no answer.
    fn failure(&self, email: &str) -> Failure {
        if self.lacks_a_scope() {
            return Failure::scope_missing();
        }
        if self.status == StatusCode::TOO_MANY_REQUESTS {
            let after = self.headers.get(RETRY_AFTER);
            return Failure::rate_limited(
                after.and_then(|after| after.to_str().ok()?.parse().ok()),
            );
        }
        if self.status.is_server_error() || self.status == StatusCode::REQUEST_TIMEOUT {
            return Failure::unreachable();
        }
        if self.status.is_redirection() {
            return Failure::unreadable(
                "Atlassian sent the request to another address, which is never followed: check the site's address",
            );
        }
        let code = match self.status {
            StatusCode::NOT_FOUND => codes::NOT_FOUND,
            _ => codes::REFUSED,
        };
        match self.words() {
            Some(words) => Failure::refused(code, &words, email),
            None => Failure::new(
                code,
                format!("Jira refused this (status {})", self.status.as_u16()),
            ),
        }
    }

    /// Jira's own sentences: `errorMessages`, and `errors` by field.
    fn words(&self) -> Option<String> {
        let said: Value = serde_json::from_slice(&self.body).ok()?;
        let messages = said["errorMessages"].as_array().into_iter().flatten();
        let messages = messages.filter_map(|one| one.as_str().map(str::to_owned));
        let fields = said["errors"].as_object().into_iter().flatten();
        let fields = fields.filter_map(|(field, why)| Some(format!("{field}: {}", why.as_str()?)));
        let all: Vec<String> = messages.chain(fields).collect();
        (!all.is_empty()).then(|| all.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a1_the_addresses_are_atlassians_and_no_part_leads_out_of_them() {
        let places = Places::atlassian();
        let site = places.site("example.atlassian.net");
        assert_eq!(
            under(site.clone(), &MYSELF).as_str(),
            "https://example.atlassian.net/rest/api/3/myself"
        );
        let gateway = under(places.gateway(), &["ex", "jira", "id"]);
        assert_eq!(gateway.as_str(), "https://api.atlassian.com/ex/jira/id");
        for part in [
            "../../evil",
            "a/b",
            "..",
            "?x=1",
            "#x",
            "//evil.example",
            "@evil.example",
        ] {
            let url = under(site.clone(), &["rest", part, "end"]);
            assert_eq!(url.host_str(), Some("example.atlassian.net"), "{part}");
            assert!(url.query().is_none() && url.fragment().is_none(), "{part}");
            assert!(url.path().starts_with("/rest/"), "{part}: {url}");
        }
    }

    #[test]
    fn a_cloud_id_is_a_uuid() {
        assert!(is_uuid("11223344-a1b2-3b33-c444-def123456789"));
        for wrong in [
            "",
            "11223344-a1b2-3b33-c444-def12345678/",
            "../../../../../../../../../../../../x",
            "11223344xa1b2x3b33xc444xdef123456789",
        ] {
            assert!(!is_uuid(wrong), "{wrong}");
        }
    }
}
