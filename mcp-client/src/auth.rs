//! Client-credentials tokens: the form a token request sends, one POST to
//! the token endpoint, and the single-flight holder of the current token.
//! Interactive sign-in: the redirect address, the pending logins and the
//! fixed texts of a failed sign-in.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::header::{ACCEPT, CONTENT_TYPE};
use rmcp::transport::auth::{AuthError, AuthorizationMetadata};
use serde_json::Value;

use crate::server::{ErrorCode, ServerError};
use crate::translate::scrub;

pub const CALLBACK_PATH: &str = "/mcp-client/oauth/callback";

/// How long a started sign-in waits for its callback.
pub const LOGIN_TTL: Duration = Duration::from_secs(600);

/// `III_MCP_CLIENT_PUBLIC_URL` as a base for the redirect URI: an `https`
/// origin (or `http` on a loopback host), with no path, query or user.
/// Anything else is refused, with why.
pub fn public_url_from(value: &str) -> Result<String, String> {
    let url = url::Url::parse(value.trim())
        .map_err(|e| format!("III_MCP_CLIENT_PUBLIC_URL is not a URL: {e}"))?;
    let secure = url.scheme() == "https"
        || (url.scheme() == "http" && crate::config::is_loopback(url.host()));
    if !secure {
        return Err("III_MCP_CLIENT_PUBLIC_URL must be https, or http on a loopback host".into());
    }
    if url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(
            "III_MCP_CLIENT_PUBLIC_URL is an origin only, with no path, query, fragment, user or password".into(),
        );
    }
    Ok(url.origin().ascii_serialization())
}

/// The redirect URI of a sign-in: on the public address the browser reaches
/// the http worker at, when one is set, so the browser comes straight back
/// to the engine; else on the engine's own http port.
pub fn redirect_uri_with(public: Option<&str>, port: Option<u16>) -> String {
    match public {
        Some(base) => format!("{base}{CALLBACK_PATH}"),
        None => format!("http://127.0.0.1:{}{CALLBACK_PATH}", port.unwrap_or(3111)),
    }
}

/// `authorize_url` with each of `params` set, replacing any value of the same name. The entry's
/// check (`config::authorize_params_issue`) allows only names that cannot redirect the code or
/// change whom it is for, so this never touches `redirect_uri`, `client_id`, `state` or the PKCE
/// challenge. `None` when `authorize_url` is not a URL.
pub fn with_authorize_params(
    authorize_url: &str,
    params: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    let mut url = url::Url::parse(authorize_url).ok()?;
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !params.contains_key(k.as_ref()))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    url.query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .extend_pairs(params.iter());
    Some(url.into())
}

/// The `state` pair of a callback address; `None` without one.
pub fn state_of(callback_url: &str) -> Option<String> {
    let url = url::Url::parse(callback_url).ok()?;
    url.query_pairs()
        .find(|(k, _)| k == "state")
        .map(|(_, v)| v.into_owned())
}

/// Whether `url` names `localhost` or a loopback IP.
pub fn is_loopback(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| crate::config::is_loopback(u.host()))
}

/// A failed sign-in's text. No arm formats the error: its fields hold what
/// rmcp or the provider sent.
pub fn login_error_text(error: &AuthError) -> String {
    const METADATA: &str = "sign-in could not start: the server's OAuth metadata could not be read";
    match error {
        AuthError::AuthorizationServerMismatch { .. }
        | AuthError::AuthorizationServerMissingIssuer { .. } => {
            "sign-in refused: the answer did not come from the expected authorization server"
        }
        AuthError::TokenExchangeFailed(_) => {
            "sign-in failed: the authorization server refused the code"
        }
        AuthError::AuthorizationFailed(_) => {
            "sign-in failed: the authorization response was not accepted"
        }
        AuthError::RegistrationFailed(_) => {
            "sign-in could not start: client registration failed; set auth.client_id for this server"
        }
        AuthError::PkceUnsupported => {
            "sign-in could not start: the authorization server does not support PKCE S256"
        }
        AuthError::MetadataError(_)
        | AuthError::NoAuthorizationSupport
        | AuthError::DiscoveryRequestFailed { .. }
        | AuthError::ProtectedResourceMetadataInvalid { .. }
        | AuthError::AuthorizationServersUnavailable { .. }
        | AuthError::HttpError(_)
        | AuthError::UrlError(_) => METADATA,
        AuthError::CredentialStoreError(reason) if reason == crate::credential_store::SCOPE_REFUSED => {
            "sign-in refused: the provider granted more scopes than the entry permits"
        }
        AuthError::CredentialStoreError(_) => {
            "the sign-in session could not be saved: the secrets worker did not answer"
        }
        _ => "sign-in failed",
    }
    .into()
}

/// What a callback's `iss` must be, recorded when the sign-in starts: the
/// rule rmcp applies to the `iss` of a callback that carries a code.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IssuerRule {
    /// The issuer of the provider's metadata.
    pub expected: Option<String>,
    /// The metadata sets `authorization_response_iss_parameter_supported`.
    pub required: bool,
}

impl IssuerRule {
    pub fn of(metadata: &AuthorizationMetadata) -> IssuerRule {
        let required = metadata
            .additional_fields
            .get("authorization_response_iss_parameter_supported")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        IssuerRule {
            expected: metadata.issuer.clone(),
            required,
        }
    }

    /// Whether `received` passes: the expected issuer exactly, or none when
    /// the provider does not require it. Without a recorded issuer, only a
    /// callback with no `iss` to a provider that requires none passes.
    pub fn accepts(&self, received: Option<&str>) -> bool {
        match (self.expected.as_deref(), received) {
            (None, None) | (Some(_), None) => !self.required,
            (None, Some(_)) => false,
            (Some(expected), Some(received)) => expected == received,
        }
    }
}

/// Whether `callback_url` holds no `code` pair at all (an empty one is a
/// code) and an `iss` that `rule` accepts.
pub fn answered_without_code(callback_url: &str, rule: &IssuerRule) -> bool {
    let Ok(url) = url::Url::parse(callback_url) else {
        return false;
    };
    let has_code = url.query_pairs().any(|(k, _)| k == "code");
    !has_code && rule.accepts(issuer_of(callback_url).as_deref())
}

/// The `iss` pair of a callback address; `None` without one.
pub fn issuer_of(callback_url: &str) -> Option<String> {
    let url = url::Url::parse(callback_url).ok()?;
    url.query_pairs()
        .find(|(k, _)| k == "iss")
        .map(|(_, v)| v.into_owned())
}

struct Pending<S> {
    server: String,
    session: S,
    started: Instant,
    /// Unix milliseconds.
    expires_at: u64,
}

/// The sign-ins waiting for their callback, by `state`: one per server,
/// each taken once, none after `LOGIN_TTL`.
pub struct PendingLogins<S> {
    by_state: Mutex<HashMap<String, Pending<S>>>,
}

impl<S> Default for PendingLogins<S> {
    fn default() -> Self {
        PendingLogins {
            by_state: Mutex::default(),
        }
    }
}

impl<S> PendingLogins<S> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops the server's older pending login.
    pub fn insert(&self, state: String, server: &str, session: S, now: Instant) {
        let expires_at = SystemTime::now()
            .checked_add(LOGIN_TTL)
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as u64);
        let mut by_state = self.by_state.lock().unwrap();
        by_state.retain(|_, p| p.server != server);
        let server = server.into();
        by_state.insert(
            state,
            Pending {
                server,
                session,
                started: now,
                expires_at,
            },
        );
    }

    /// Select the account lock before consuming the state. Cancellation
    /// while waiting still wins when take_if checks the state again.
    pub(crate) fn server_for(&self, state: &str) -> Option<String> {
        self.by_state
            .lock()
            .unwrap()
            .get(state)
            .map(|p| p.server.clone())
    }

    /// The server and session `state` started; once.
    pub fn take(&self, state: &str, now: Instant) -> Option<(String, S)> {
        let p = self.by_state.lock().unwrap().remove(state)?;
        (now.saturating_duration_since(p.started) < LOGIN_TTL).then_some((p.server, p.session))
    }

    /// The server and session `state` started, when `pass` accepts that
    /// session; once. A refused entry stays; an expired one is dropped.
    pub fn take_if(
        &self,
        state: &str,
        now: Instant,
        pass: impl FnOnce(&S) -> bool,
    ) -> Option<(String, S)> {
        let mut by_state = self.by_state.lock().unwrap();
        let p = by_state.get(state)?;
        let live = now.saturating_duration_since(p.started) < LOGIN_TTL;
        if live && !pass(&p.session) {
            return None;
        }
        let p = by_state.remove(state)?;
        live.then_some((p.server, p.session))
    }

    /// Whether a login was pending for `server`.
    pub fn cancel(&self, server: &str) -> bool {
        let mut by_state = self.by_state.lock().unwrap();
        let before = by_state.len();
        by_state.retain(|_, p| p.server != server);
        by_state.len() != before
    }

    /// The expiry of the server's pending login, in unix milliseconds.
    pub fn pending(&self, server: &str, now: Instant) -> Option<u64> {
        let mut by_state = self.by_state.lock().unwrap();
        by_state.retain(|_, p| now.saturating_duration_since(p.started) < LOGIN_TTL);
        by_state
            .values()
            .find(|p| p.server == server)
            .map(|p| p.expires_at)
    }
}

/// The form body of a client-credentials token request; `scope` as written.
pub fn token_request_body(client_id: &str, client_secret: &str, scope: Option<&str>) -> String {
    let mut form = url::form_urlencoded::Serializer::new(String::new());
    form.append_pair("grant_type", "client_credentials")
        .append_pair("client_id", client_id)
        .append_pair("client_secret", client_secret);
    if let Some(scope) = scope {
        form.append_pair("scope", scope);
    }
    form.finish()
}

/// The client of every token request: never follows a redirect, so the
/// client secret goes to the configured origin only, and keeps no idle
/// connection.
pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(0)
        .build()
        .expect("a reqwest client needs the rustls provider installed at start")
}

/// One token request. A refusal names the endpoint's `error_description`,
/// else its `error`, else the status: never the token, the body, the client
/// secret or a reqwest error, whose text carries the URL.
pub async fn mint(
    http: &reqwest::Client,
    token_url: &str,
    body: String,
) -> Result<String, ServerError> {
    // Scrubbed before the cut, which could leave part of it unmatched.
    let secret: Vec<String> = url::form_urlencoded::parse(body.as_bytes())
        .filter(|(k, _)| k == "client_secret")
        .map(|(_, v)| v.into_owned())
        .collect();
    let unreachable =
        || ServerError::new(ErrorCode::ConnectFailed, "token endpoint did not answer");
    let rejected = |detail: &str| {
        let message = format!("token request rejected: {detail}");
        ServerError::new(ErrorCode::CredentialRejected, message)
    };
    let response = http
        .post(token_url)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ACCEPT, "application/json")
        .timeout(Duration::from_secs(30))
        .body(body)
        .send()
        .await
        .map_err(|_| unreachable())?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|_| unreachable())?;
    let answer: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    if !status.is_success() {
        let detail = match answer["error_description"]
            .as_str()
            .or(answer["error"].as_str())
        {
            Some(words) => scrub(words, &secret).chars().take(200).collect(),
            None => format!("HTTP {}", status.as_u16()),
        };
        return Err(rejected(&detail));
    }
    match answer["access_token"].as_str() {
        Some(token) if !token.is_empty() => Ok(token.into()),
        _ => Err(rejected("the answer holds no access_token")),
    }
}

/// The current token of one server. Concurrent callers share one POST: the
/// lock is held across it. No `Debug`: it holds the client secret.
pub struct Minter {
    http: reqwest::Client,
    token_url: String,
    body: String,
    token: tokio::sync::Mutex<Option<String>>,
}

impl Minter {
    pub fn new(http: reqwest::Client, token_url: String, body: String) -> Minter {
        Minter {
            http,
            token_url,
            body,
            token: tokio::sync::Mutex::new(None),
        }
    }

    /// The token held, else a new one.
    pub async fn token(&self) -> Result<String, ServerError> {
        let mut held = self.token.lock().await;
        if let Some(token) = &*held {
            return Ok(token.clone());
        }
        let token = mint(&self.http, &self.token_url, self.body.clone()).await?;
        *held = Some(token.clone());
        Ok(token)
    }

    /// Drops the token held: the next `token` mints.
    pub async fn invalidate(&self) {
        *self.token.lock().await = None;
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn authorize_params_are_set_and_nothing_else_changes() {
        let start = "https://as.example/authorize?response_type=code&client_id=c&state=s&redirect_uri=https%3A%2F%2Fe.example%2Fcb&prompt=none";
        let params = std::collections::BTreeMap::from([
            ("access_type".to_string(), "offline".to_string()),
            ("prompt".to_string(), "consent".to_string()),
        ]);
        let done = with_authorize_params(start, &params).unwrap();
        let pairs: Vec<(String, String)> = url::Url::parse(&done)
            .unwrap()
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        let get = |k: &str| {
            pairs
                .iter()
                .filter(|(n, _)| n == k)
                .map(|(_, v)| v.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(get("access_type"), ["offline"]);
        assert_eq!(get("prompt"), ["consent"], "replaced, never doubled");
        assert_eq!(get("client_id"), ["c"]);
        assert_eq!(get("state"), ["s"]);
        assert_eq!(get("redirect_uri"), ["https://e.example/cb"]);
        assert_eq!(
            with_authorize_params(start, &Default::default())
                .map(|u| url::Url::parse(&u).unwrap().query_pairs().count()),
            Some(5)
        );
        assert_eq!(with_authorize_params("not a url", &params), None);
    }

    use super::*;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn an_echoed_client_secret_is_scrubbed_before_the_cut() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let secret = "secret-across-the-cut-0123456789";
        let words = format!("{}{secret} tail", "x".repeat(190));
        let reply = serde_json::json!({"error": "invalid_client", "error_description": words});
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::method("POST"))
            .respond_with(ResponseTemplate::new(401).set_body_json(reply))
            .mount(&server)
            .await;
        let body = token_request_body("app", secret, None);
        let err = mint(&http_client(), &server.uri(), body).await.unwrap_err();
        for start in 0..=secret.len() - 6 {
            let piece = &secret[start..start + 6];
            assert!(!err.message.contains(piece), "{piece} in {}", err.message);
        }
        assert!(err.message.ends_with("[redacted]"), "{}", err.message);
    }

    const CB: &str = "http://127.0.0.1:3111/mcp-client/oauth/callback";

    #[test]
    fn redirect_uri_uses_the_http_port_or_3111() {
        assert_eq!(
            redirect_uri_with(None, Some(8080)),
            "http://127.0.0.1:8080/mcp-client/oauth/callback"
        );
        assert_eq!(redirect_uri_with(None, None), CB);
    }

    #[test]
    fn a_public_url_puts_the_redirect_where_the_browser_reaches_the_engine() {
        let base = public_url_from("https://engine.example.ts.net:3111/").unwrap();
        assert_eq!(base, "https://engine.example.ts.net:3111");
        assert_eq!(
            redirect_uri_with(Some(&base), Some(8080)),
            "https://engine.example.ts.net:3111/mcp-client/oauth/callback"
        );
        assert_eq!(
            public_url_from("http://127.0.0.1:3111").unwrap(),
            "http://127.0.0.1:3111"
        );
        assert_eq!(
            public_url_from("http://localhost:3111").unwrap(),
            "http://localhost:3111"
        );
        for refused in [
            "http://engine.example.com",
            "https://engine.example.com/base",
            "https://engine.example.com/?x=1",
            "https://user@engine.example.com",
            "https://:pw@engine.example.com",
            "https://engine.example.com/#x",
            "not a url",
        ] {
            assert!(public_url_from(refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn state_of_reads_only_the_state_pair() {
        let with_code = format!("{CB}?code=c&state=abc&iss=https%3A%2F%2Fas");
        assert_eq!(state_of(&with_code).as_deref(), Some("abc"));
        let denied = format!("{CB}?error=access_denied&state=abc");
        assert_eq!(state_of(&denied).as_deref(), Some("abc"));
        assert_eq!(state_of(&format!("{CB}?code=c")), None);
        assert_eq!(state_of("not a url"), None);
    }

    #[test]
    fn a_pending_login_is_single_use_and_found_by_state_only() {
        let (p, t0) = (PendingLogins::new(), Instant::now());
        p.insert("s1".into(), "linear", 7u32, t0);
        assert_eq!(p.take("wrong", t0), None);
        assert!(
            p.pending("linear", t0).is_some(),
            "a wrong state consumed nothing"
        );
        assert_eq!(p.take("s1", t0), Some(("linear".into(), 7)));
        assert_eq!(p.take("s1", t0), None, "a replay");
        assert_eq!(p.pending("linear", t0), None);
        p.insert("s2".into(), "linear", 8u32, t0);
        assert_eq!(p.take_if("s2", t0, |_| false), None);
        assert!(p.pending("linear", t0).is_some(), "a refused take keeps it");
        assert_eq!(p.take_if("s2", t0, |_| true), Some(("linear".into(), 8)));
        assert_eq!(p.take_if("s2", t0, |_| true), None, "a replay");
    }

    #[test]
    fn a_pending_login_lives_ten_minutes() {
        let (p, t0) = (PendingLogins::new(), Instant::now());
        p.insert("s1".into(), "linear", 1u32, t0);
        assert!(p.pending("linear", t0 + Duration::from_secs(599)).is_some());
        assert_eq!(p.pending("linear", t0 + LOGIN_TTL), None);
        assert_eq!(p.take("s1", t0 + LOGIN_TTL), None);
        assert_eq!(p.take("s1", t0), None, "an expired entry is gone for good");
    }

    #[test]
    fn one_pending_login_per_server_and_cancel_drops_it() {
        let (p, t0) = (PendingLogins::new(), Instant::now());
        p.insert("s1".into(), "linear", 1u32, t0);
        p.insert("s2".into(), "linear", 2, t0);
        p.insert("s3".into(), "other", 3, t0);
        assert_eq!(p.take("s1", t0), None);
        assert!(p.cancel("other"));
        assert!(!p.cancel("other"));
        assert_eq!(p.take("s3", t0), None);
        assert_eq!(p.take("s2", t0), Some(("linear".into(), 2)));
    }

    #[test]
    fn pending_reports_the_expiry_in_unix_milliseconds() {
        let (p, t0) = (PendingLogins::new(), Instant::now());
        p.insert("s1".into(), "linear", 1u32, t0);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let expires_at = p.pending("linear", t0).unwrap();
        assert!(
            (now_ms + 599_000..=now_ms + 601_000).contains(&expires_at),
            "{expires_at} vs {now_ms}"
        );
    }

    #[test]
    fn only_loopback_hosts_count_as_loopback() {
        for url in [
            "http://127.0.0.1:8080/mcp",
            "http://localhost/mcp",
            "http://[::1]:9/mcp",
        ] {
            assert!(is_loopback(url), "{url}");
        }
        for url in [
            "https://mcp.linear.app/mcp",
            "http://10.0.0.9/mcp",
            "https://localhost.evil.example/mcp",
            "nope",
        ] {
            assert!(!is_loopback(url), "{url}");
        }
    }

    #[test]
    fn login_errors_never_quote_what_rmcp_or_the_provider_said() {
        const LEAK: &str = "leak-7f3a9c";
        let rows = [
            (
                AuthError::AuthorizationServerMismatch {
                    expected_issuer: LEAK.into(),
                    received_issuer: LEAK.into(),
                },
                "sign-in refused: the answer did not come from the expected authorization server",
            ),
            (
                AuthError::AuthorizationServerMissingIssuer {
                    expected_issuer: LEAK.into(),
                },
                "sign-in refused: the answer did not come from the expected authorization server",
            ),
            (
                AuthError::TokenExchangeFailed(LEAK.into()),
                "sign-in failed: the authorization server refused the code",
            ),
            (
                AuthError::AuthorizationFailed(LEAK.into()),
                "sign-in failed: the authorization response was not accepted",
            ),
            (
                AuthError::RegistrationFailed(LEAK.into()),
                "sign-in could not start: client registration failed; set auth.client_id for this server",
            ),
            (
                AuthError::PkceUnsupported,
                "sign-in could not start: the authorization server does not support PKCE S256",
            ),
            (
                AuthError::MetadataError(LEAK.into()),
                "sign-in could not start: the server's OAuth metadata could not be read",
            ),
            (
                AuthError::NoAuthorizationSupport,
                "sign-in could not start: the server's OAuth metadata could not be read",
            ),
            (
                AuthError::CredentialStoreError(LEAK.into()),
                "the sign-in session could not be saved: the secrets worker did not answer",
            ),
            (AuthError::InternalError(LEAK.into()), "sign-in failed"),
        ];
        for (error, text) in rows {
            assert_eq!(login_error_text(&error), text);
        }
    }

    #[test]
    fn the_issuer_rule_of_a_codeless_answer_is_the_code_path_rule() {
        const AS: &str = "https://as.example";
        let rule = |expected: Option<&str>, required| IssuerRule {
            expected: expected.map(String::from),
            required,
        };
        let rows = [
            (rule(Some(AS), true), Some(AS), true),
            (rule(Some(AS), true), Some("https://evil.example"), false),
            (rule(Some(AS), true), None, false),
            (rule(Some(AS), false), None, true),
            (rule(Some(AS), false), Some("https://as.example/"), false),
            (rule(None, false), None, true),
            (rule(None, false), Some(AS), false),
            (rule(None, true), None, false),
        ];
        for (rule, received, accepted) in rows {
            assert_eq!(rule.accepts(received), accepted, "{rule:?} {received:?}");
        }
        let strict = rule(Some(AS), true);
        let denied = format!("{CB}?state=s&iss=https%3A%2F%2Fas.example");
        assert!(answered_without_code(&denied, &strict));
        let empty_code = format!("{CB}?code=&state=s&iss=https%3A%2F%2Fas.example");
        assert!(
            !answered_without_code(&empty_code, &strict),
            "an empty code is a code"
        );
        assert!(!answered_without_code(&format!("{CB}?state=s"), &strict));
        let metadata: AuthorizationMetadata = serde_json::from_value(serde_json::json!({
            "authorization_endpoint": "https://as.example/authorize",
            "token_endpoint": "https://as.example/token",
            "issuer": AS,
            "authorization_response_iss_parameter_supported": true
        }))
        .unwrap();
        assert_eq!(IssuerRule::of(&metadata), strict);
    }

    #[test]
    fn token_body_is_form_encoded_and_keeps_the_scope_verbatim() {
        assert_eq!(
            token_request_body("app id", "s&cret=", Some("read,write")),
            "grant_type=client_credentials&client_id=app+id&client_secret=s%26cret%3D&scope=read%2Cwrite"
        );
        assert_eq!(
            token_request_body("a", "b", None),
            "grant_type=client_credentials&client_id=a&client_secret=b"
        );
    }
}
