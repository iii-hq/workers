//! Talking to a provider: its description, the address a person signs in at, and the requests for tokens.
//!
//! The protocol is the `oauth2` crate's. Every request goes through [`ProviderClient::send`], which follows no redirect
//! and limits how long an answer takes and how large it gets.
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use oauth2::basic::{
    BasicClient, BasicErrorResponse, BasicErrorResponseType, BasicRevocationErrorResponse,
    BasicTokenIntrospectionResponse, BasicTokenType,
};
use oauth2::http::{self, StatusCode, header};
use oauth2::{
    AuthType, AuthUrl, AuthorizationCode, Client, ClientId, ClientSecret, CsrfToken,
    EndpointNotSet, EndpointSet, ExtraTokenFields, HttpRequest, HttpResponse, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, RefreshToken, RequestTokenError, Scope, StandardRevocableToken,
    StandardTokenResponse, SyncHttpClient, TokenResponse, TokenUrl,
};
use serde::{Deserialize, Serialize};
use url::{Url, form_urlencoded};

use crate::config::{Addresses, ClientAuth, Provider, Token, address};
use crate::error::Trouble;
use crate::secret::Secret;

/// Less than the worker waits when it is told to stop, so that an answer can still be saved.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(7);
const MAX_ANSWER: usize = 256 * 1024;
/// How long a description is good for.
const DESCRIPTION_LIFE: Duration = Duration::from_secs(3600);

/// Where a provider does what, and what it promises.
#[derive(Clone, Debug)]
pub struct Endpoints {
    /// From the description; `None` for addresses out of the settings.
    pub issuer: Option<String>,
    /// It promises to name itself on the way back.
    pub names_itself: bool,
    pub authorize: Option<Url>,
    pub token: Url,
    pub revoke: Option<Url>,
    /// It says that it takes no S256.
    pub no_pkce: bool,
    /// The app's secret goes into the form, and into the `Authorization` header otherwise.
    pub secret_in_form: bool,
}

impl Endpoints {
    // Discovery lists the server's choices. Two apps at the same issuer can use different ones.
    fn use_form(&self, provider: &Provider) -> bool {
        match provider.token_endpoint_auth_method {
            Some(ClientAuth::ClientSecretBasic) => false,
            Some(ClientAuth::ClientSecretPost | ClientAuth::None) => true,
            None => self.secret_in_form,
        }
    }

    /// Whether a way back that says `iss` (or nothing) comes from this provider.
    pub fn came_from(&self, iss: Option<&str>) -> bool {
        match (self.issuer.as_deref(), iss) {
            (Some(issuer), Some(iss)) => issuer == iss,
            (_, None) => !self.names_itself,
            (None, Some(_)) => false,
        }
    }
}

/// What a provider gave.
pub struct Answer {
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    /// Seconds from now.
    pub expires_in: Option<u64>,
    /// `None`: as asked.
    pub scopes: Option<Vec<String>>,
    /// OpenID Connect's: who signed in.
    pub id_token: Option<Secret>,
}

/// What OpenID Connect adds to a token answer. `Debug` prints no value.
#[derive(Debug, Serialize, Deserialize)]
struct Identity {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id_token: Option<Secret>,
}

impl ExtraTokenFields for Identity {}

type Given = StandardTokenResponse<Identity, BasicTokenType>;

/// The address to sign in at, and what has to match on the way back.
pub struct Handoff {
    pub url: Url,
    pub state: Secret,
    pub verifier: Secret,
}

/// Fresh and unguessable: 32 random bytes, in characters an address and a cookie take.
pub fn random() -> Secret {
    Secret::new(CsrfToken::new_random_len(32).into_secret())
}

/// The address to sign in at for `token`, with a `nonce` for its ID token. `None`: this provider has none.
pub fn hand_off(
    token: &Token,
    endpoints: &Endpoints,
    redirect: &RedirectUrl,
    nonce: Option<&str>,
) -> Option<Handoff> {
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let client = BasicClient::new(ClientId::new(token.provider.client_id.clone()))
        .set_auth_uri(AuthUrl::from_url(endpoints.authorize.clone()?))
        .set_redirect_uri(redirect.clone());
    let mut request = client
        .authorize_url(|| CsrfToken::new_random_len(32))
        .set_pkce_challenge(challenge)
        .add_scopes(token.scopes.iter().cloned().map(Scope::new));
    for (name, value) in &token.provider.authorize_params {
        request = request.add_extra_param(name.clone(), value.clone());
    }
    if let Some(nonce) = nonce {
        request = request.add_extra_param("nonce", nonce.to_owned());
    }
    let (url, state) = request.url();
    Some(Handoff {
        url,
        state: Secret::new(state.into_secret()),
        verifier: Secret::new(verifier.into_secret()),
    })
}

/// No answer that counts as one. It says nothing more: reqwest's own errors carry the address.
#[derive(Debug)]
struct NoAnswer;

impl fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the provider did not answer")
    }
}

impl std::error::Error for NoAnswer {}

type Sent = Pin<Box<dyn Future<Output = Result<HttpResponse, NoAnswer>> + Send>>;

type TokenError = RequestTokenError<NoAnswer, BasicErrorResponse>;

/// Stands in for the network: the crate writes a request and reads an answer here, and [`ProviderClient::send`] does
/// the rest. Futures that borrow the crate's async client are not `Send` for the compiler.
#[derive(Default)]
struct Wire {
    request: Mutex<Option<HttpRequest>>,
    answer: Mutex<Option<HttpResponse>>,
}

impl Wire {
    /// The request that `ask` would send.
    fn write(ask: impl FnOnce(&Self) -> Result<Given, TokenError>) -> Result<HttpRequest, Trouble> {
        let wire = Self::default();
        // There is no answer yet, so this is always an error.
        let _ = ask(&wire);
        take(&wire.request).ok_or(Trouble::Unreadable)
    }
}

fn take<T>(from: &Mutex<Option<T>>) -> Option<T> {
    from.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl SyncHttpClient for Wire {
    type Error = NoAnswer;

    fn call(&self, request: HttpRequest) -> Result<HttpResponse, NoAnswer> {
        take(&self.answer).ok_or_else(|| {
            *self.request.lock().unwrap_or_else(PoisonError::into_inner) = Some(request);
            NoAnswer
        })
    }
}

type TokenClient<HasTokenUrl = EndpointSet> = Client<
    BasicErrorResponse,
    Given,
    BasicTokenIntrospectionResponse,
    StandardRevocableToken,
    BasicRevocationErrorResponse,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    HasTokenUrl,
>;

/// The part of a description this worker goes by (RFC 8414, OpenID Connect Discovery).
#[derive(Deserialize)]
struct Description {
    issuer: String,
    authorization_endpoint: Option<String>,
    token_endpoint: Option<String>,
    revocation_endpoint: Option<String>,
    code_challenge_methods_supported: Option<Vec<String>>,
    token_endpoint_auth_methods_supported: Option<Vec<String>>,
    authorization_response_iss_parameter_supported: Option<bool>,
}

pub struct ProviderClient {
    http: reqwest::Client,
    described: Mutex<HashMap<String, (Instant, Endpoints)>>,
}

impl ProviderClient {
    pub fn new(timeout: Duration) -> Self {
        Self {
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(timeout)
                .build()
                .expect("the HTTP client builds"),
            described: Mutex::default(),
        }
    }

    fn send(&self, request: HttpRequest) -> Sent {
        let http = self.http.clone();
        Box::pin(async move {
            let request = reqwest::Request::try_from(request).map_err(|_| NoAnswer)?;
            let mut response = http.execute(request).await.map_err(|_| NoAnswer)?;
            let status = response.status();
            if status.is_server_error()
                || status == StatusCode::TOO_MANY_REQUESTS
                || status == StatusCode::REQUEST_TIMEOUT
            {
                return Err(NoAnswer);
            }
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| NoAnswer)? {
                if body.len() + chunk.len() > MAX_ANSWER {
                    return Err(NoAnswer);
                }
                body.extend_from_slice(&chunk);
            }
            let mut answer = http::Response::builder().status(status);
            if let Some(kind) = response.headers().get(header::CONTENT_TYPE) {
                answer = answer.header(header::CONTENT_TYPE, kind);
            }
            answer.body(body).map_err(|_| NoAnswer)
        })
    }

    /// The provider's addresses, from its description or the settings.
    pub async fn endpoints(&self, provider: &Provider) -> Result<Endpoints, Trouble> {
        let issuer = match &provider.addresses {
            Addresses::Given { authorize, token } => {
                return Ok(Endpoints {
                    issuer: None,
                    names_itself: false,
                    authorize: authorize.clone(),
                    token: token.clone(),
                    revoke: None,
                    no_pkce: false,
                    secret_in_form: true,
                });
            }
            Addresses::Issuer(issuer) => issuer,
        };
        let known = self
            .described
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(issuer)
            .cloned();
        let endpoints = match known {
            Some((at, endpoints)) if at.elapsed() < DESCRIPTION_LIFE => return Ok(endpoints),
            known => match (self.describe(issuer).await, known) {
                // Its other addresses may well answer.
                (Err(Trouble::Unreachable), Some((_, endpoints))) => return Ok(endpoints),
                (described, _) => described?,
            },
        };
        self.described
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(issuer.clone(), (Instant::now(), endpoints.clone()));
        Ok(endpoints)
    }

    async fn describe(&self, issuer: &str) -> Result<Endpoints, Trouble> {
        let url = address(issuer).map_err(|_| Trouble::Unreadable)?;
        for place in description_places(&url) {
            let request = http::Request::get(place.as_str())
                .header(header::ACCEPT, "application/json")
                .body(Vec::new())
                .map_err(|_| Trouble::Unreadable)?;
            let answer = self
                .send(request)
                .await
                .map_err(|NoAnswer| Trouble::Unreachable)?;
            if answer.status() == StatusCode::OK {
                return read_description(issuer, answer.body());
            }
        }
        Err(Trouble::Unreadable)
    }

    /// Trades the code of a sign-in for its tokens.
    pub async fn exchange(
        &self,
        provider: &Provider,
        endpoints: &Endpoints,
        app_secret: Option<&Secret>,
        code: &str,
        verifier: &Secret,
        redirect: &RedirectUrl,
    ) -> Result<Answer, Trouble> {
        let client = token_client(provider, endpoints, app_secret);
        let ask = || {
            client
                .exchange_code(AuthorizationCode::new(code.to_owned()))
                .set_pkce_verifier(PkceCodeVerifier::new(verifier.expose().to_owned()))
                .set_redirect_uri(Cow::Borrowed(redirect))
        };
        let request = Wire::write(|wire| ask().request(wire))?;
        let answer = self.answer(request).await?;
        read_answer(ask().request(&answer))
    }

    pub async fn refresh(
        &self,
        provider: &Provider,
        app_secret: Option<&Secret>,
        refresh_token: &Secret,
    ) -> Result<Answer, Trouble> {
        let endpoints = self.endpoints(provider).await?;
        let client = token_client(provider, &endpoints, app_secret);
        let refresh_token = RefreshToken::new(refresh_token.expose().to_owned());
        let ask = || client.exchange_refresh_token(&refresh_token);
        let request = Wire::write(|wire| ask().request(wire))?;
        let answer = self.answer(request).await?;
        read_answer(ask().request(&answer))
    }

    pub async fn client_credentials(
        &self,
        token: &Token,
        app_secret: Option<&Secret>,
    ) -> Result<Answer, Trouble> {
        let endpoints = self.endpoints(&token.provider).await?;
        let client = token_client(&token.provider, &endpoints, app_secret);
        let ask = || {
            client
                .exchange_client_credentials()
                .add_scopes(token.scopes.iter().cloned().map(Scope::new))
        };
        let request = Wire::write(|wire| ask().request(wire))?;
        let answer = self.answer(request).await?;
        read_answer(ask().request(&answer))
    }

    async fn answer(&self, request: HttpRequest) -> Result<Wire, Trouble> {
        let answer = self.send(request).await;
        let answer = answer.map_err(|NoAnswer| Trouble::Unreachable)?;
        // Some say this in words of their own, which the crate can't read.
        let said = |body: &[u8]| serde_json::from_slice::<serde_json::Value>(body).ok();
        if answer.status() == StatusCode::UNAUTHORIZED
            && !said(answer.body()).is_some_and(|body| body["error"].is_string())
        {
            return Err(Trouble::AppRefused);
        }
        Ok(Wire {
            answer: Mutex::new(Some(answer)),
            ..Wire::default()
        })
    }

    /// Ends `token` at the provider (RFC 7009), and says whether that worked.
    pub async fn revoke(
        &self,
        provider: &Provider,
        app_secret: Option<&Secret>,
        token: &Secret,
    ) -> bool {
        // By hand: the crate takes no address on this machine here.
        let Ok(endpoints) = self.endpoints(provider).await else {
            return false;
        };
        let Some(revoke) = &endpoints.revoke else {
            return false;
        };
        let Some(request) = revocation(provider, &endpoints, revoke, app_secret, token) else {
            return false;
        };
        self.send(request)
            .await
            .is_ok_and(|answer| answer.status() == StatusCode::OK)
    }
}

fn revocation(
    provider: &Provider,
    endpoints: &Endpoints,
    revoke: &Url,
    app_secret: Option<&Secret>,
    token: &Secret,
) -> Option<HttpRequest> {
    let mut form = form_urlencoded::Serializer::new(String::new());
    form.append_pair("token", token.expose());
    let mut request = http::Request::post(revoke.as_str())
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
    match app_secret {
        Some(secret) if !endpoints.use_form(provider) => {
            request = request.header(header::AUTHORIZATION, basic(&provider.client_id, secret));
        }
        _ => {
            form.append_pair("client_id", &provider.client_id);
            if let Some(secret) = app_secret {
                form.append_pair("client_secret", secret.expose());
            }
        }
    }
    request.body(form.finish().into_bytes()).ok()
}

fn token_client(
    provider: &Provider,
    endpoints: &Endpoints,
    app_secret: Option<&Secret>,
) -> TokenClient {
    let client = TokenClient::<EndpointNotSet>::new(ClientId::new(provider.client_id.clone()))
        .set_token_uri(TokenUrl::from_url(endpoints.token.clone()))
        .set_auth_type(if endpoints.use_form(provider) {
            AuthType::RequestBody
        } else {
            AuthType::BasicAuth
        });
    match app_secret {
        Some(secret) => client.set_client_secret(ClientSecret::new(secret.expose().to_owned())),
        None => client,
    }
}

/// RFC 6749, 2.3.1: both are form-encoded first.
fn basic(client_id: &str, secret: &Secret) -> String {
    let encode =
        |text: &str| -> String { form_urlencoded::byte_serialize(text.as_bytes()).collect() };
    let pair = format!("{}:{}", encode(client_id), encode(secret.expose()));
    format!("Basic {}", BASE64.encode(pair))
}

/// OpenID Connect puts its description behind the issuer's path, RFC 8414 before it.
fn description_places(issuer: &Url) -> [Url; 2] {
    let path = issuer.path().trim_end_matches('/');
    let at = |path: String| {
        let mut url = issuer.clone();
        url.set_path(&path);
        url
    };
    [
        at(format!("{path}/.well-known/openid-configuration")),
        at(format!("/.well-known/oauth-authorization-server{path}")),
    ]
}

fn read_description(issuer: &str, body: &[u8]) -> Result<Endpoints, Trouble> {
    let description: Description = serde_json::from_slice(body).map_err(|_| Trouble::Unreadable)?;
    if description.issuer != issuer {
        return Err(Trouble::OtherIssuer);
    }
    let place = |text: Option<String>| {
        text.map(|text| address(&text).map_err(|_| Trouble::Unreadable))
            .transpose()
    };
    let lists = |list: &Option<Vec<String>>, what: &str| {
        list.as_ref()
            .is_some_and(|list| list.iter().any(|entry| entry == what))
    };
    let challenges = &description.code_challenge_methods_supported;
    Ok(Endpoints {
        names_itself: description
            .authorization_response_iss_parameter_supported
            .unwrap_or(false),
        no_pkce: challenges.is_some() && !lists(challenges, "S256"),
        secret_in_form: lists(
            &description.token_endpoint_auth_methods_supported,
            "client_secret_post",
        ),
        authorize: place(description.authorization_endpoint)?,
        token: place(description.token_endpoint)?.ok_or(Trouble::Unreadable)?,
        revoke: place(description.revocation_endpoint)?,
        issuer: Some(description.issuer),
    })
}

fn read_answer(answer: Result<Given, TokenError>) -> Result<Answer, Trouble> {
    let answer = answer.map_err(|error| match error {
        RequestTokenError::Request(NoAnswer) => Trouble::Unreachable,
        RequestTokenError::ServerResponse(refusal) => match refusal.error() {
            BasicErrorResponseType::InvalidGrant => Trouble::NeedsSignIn,
            // OpenID Connect's: the person has to do something at the provider first, as with a new rule of Microsoft's.
            BasicErrorResponseType::Extension(code)
                if matches!(
                    code.as_str(),
                    "interaction_required" | "login_required" | "consent_required"
                ) =>
            {
                Trouble::NeedsSignIn
            }
            BasicErrorResponseType::InvalidClient | BasicErrorResponseType::UnauthorizedClient => {
                Trouble::AppRefused
            }
            _ => Trouble::Refused,
        },
        _ => Trouble::Unreadable,
    })?;
    if *answer.token_type() != BasicTokenType::Bearer {
        return Err(Trouble::NotBearer);
    }
    let access_token = answer.access_token().secret();
    if access_token.is_empty() {
        return Err(Trouble::Unreadable);
    }
    let words = |scopes: &Vec<Scope>| {
        scopes
            .iter()
            .map(|scope| scope.as_str().to_owned())
            .filter(|scope| !scope.is_empty())
            .collect()
    };
    Ok(Answer {
        access_token: Secret::new(access_token.as_str()),
        refresh_token: answer
            .refresh_token()
            .filter(|token| !token.secret().is_empty())
            .map(|token| Secret::new(token.secret().as_str())),
        expires_in: answer.expires_in().map(|life| life.as_secs()),
        scopes: answer.scopes().map(words),
        id_token: answer.extra_fields().id_token.clone(),
    })
}

#[cfg(test)]
mod tests;
