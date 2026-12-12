//! What an account logs in with. A credential is either a username and
//! password (IMAP `LOGIN`, SMTP `PLAIN`/`LOGIN`) or an OAuth access token
//! (`XOAUTH2` on both), decoded from the account's configuration or from
//! `auth::get_token`.

use std::fmt;

use iii_sdk::errors::Error;
use serde_json::{Value, json};

/// A decoded login. `Debug` never prints the secret.
#[derive(Clone, PartialEq)]
pub enum Credential {
    Password {
        username: String,
        password: String,
    },
    OAuth {
        username: String,
        access_token: String,
        /// Unix seconds the token stops being valid, when the store says.
        expires_at: Option<i64>,
    },
}

impl Credential {
    /// Decodes `{ "type": "oauth", "username", "access_token", "expires_at"? }`
    /// (`"oauth2"` is accepted too; `expires_at` in Unix seconds) as an OAuth
    /// credential; any other payload is read as before, as `{ "username",
    /// "password" }`. A store that wraps the credential as
    /// `{ "credential": { … } }` is unwrapped. An OAuth payload without
    /// `username` logs in as `fallback_username`, the transport's configured
    /// `username`.
    pub fn decode(value: &Value, fallback_username: Option<&str>) -> Result<Self, Error> {
        let value = value
            .get("credential")
            .filter(|c| c.is_object())
            .unwrap_or(value);
        let field = |name: &str| value.get(name).and_then(Value::as_str);
        let kind = field("type").unwrap_or_default();
        if kind.eq_ignore_ascii_case("oauth") || kind.eq_ignore_ascii_case("oauth2") {
            let username = field("username")
                .filter(|u| !u.is_empty())
                .or(fallback_username.filter(|u| !u.is_empty()))
                .ok_or_else(|| missing("username"))?;
            let access_token = field("access_token")
                .filter(|t| !t.is_empty())
                .ok_or_else(|| missing("access_token"))?;
            return Ok(Self::OAuth {
                username: username.to_string(),
                access_token: access_token.to_string(),
                expires_at: value
                    .get("expires_at")
                    .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))),
            });
        }
        let username = field("username").ok_or_else(|| missing("username"))?;
        let password = field("password").ok_or_else(|| missing("password"))?;
        Ok(Self::Password {
            username: username.to_string(),
            password: password.to_string(),
        })
    }

    pub fn username(&self) -> &str {
        match self {
            Self::Password { username, .. } | Self::OAuth { username, .. } => username,
        }
    }

    pub fn is_oauth(&self) -> bool {
        matches!(self, Self::OAuth { .. })
    }

    pub fn expires_at(&self) -> Option<i64> {
        match self {
            Self::OAuth { expires_at, .. } => *expires_at,
            Self::Password { .. } => None,
        }
    }

    fn access_token(&self) -> Option<&str> {
        match self {
            Self::OAuth { access_token, .. } => Some(access_token),
            Self::Password { .. } => None,
        }
    }

    /// Whether the store says the token is no longer valid at `now`.
    pub fn expired(&self, now: i64) -> bool {
        self.expires_at().is_some_and(|at| at <= now)
    }

    /// Whether the token expires within [`TOKEN_EXPIRY_MARGIN_SECS`] of `now`.
    pub fn expiring(&self, now: i64) -> bool {
        expiring(self.expires_at(), now)
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { username, .. } => f
                .debug_struct("Password")
                .field("username", username)
                .finish_non_exhaustive(),
            Self::OAuth {
                username,
                expires_at,
                ..
            } => f
                .debug_struct("OAuth")
                .field("username", username)
                .field("expires_at", expires_at)
                .finish_non_exhaustive(),
        }
    }
}

/// The SASL `XOAUTH2` initial client response, before base64:
/// `user=<username>^Aauth=Bearer <token>^A^A`
/// (https://developers.google.com/gmail/imap/xoauth2-protocol).
pub fn xoauth2_initial_response(username: &str, access_token: &str) -> String {
    format!("user={username}\x01auth=Bearer {access_token}\x01\x01")
}

/// `async_imap` authenticator for `AUTHENTICATE XOAUTH2`. The first
/// continuation gets the initial response. A refused token draws a second
/// continuation carrying the server's error; the protocol answers it with an
/// empty line, after which the server sends `NO`.
pub struct XOAuth2 {
    initial: Option<String>,
}

impl XOAuth2 {
    pub fn new(username: &str, access_token: &str) -> Self {
        Self {
            initial: Some(xoauth2_initial_response(username, access_token)),
        }
    }
}

impl async_imap::Authenticator for XOAuth2 {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> String {
        self.initial.take().unwrap_or_default()
    }
}

/// Why a login attempt failed. `Refused` means the server said no to the
/// credential itself, which a fresh token can fix; anything else is `Failed`.
#[derive(Debug)]
pub enum LoginError {
    Refused(Error),
    Failed(Error),
}

impl From<Error> for LoginError {
    fn from(e: Error) -> Self {
        Self::Failed(e)
    }
}

impl From<LoginError> for Error {
    fn from(e: LoginError) -> Self {
        match e {
            LoginError::Refused(e) | LoginError::Failed(e) => e,
        }
    }
}

/// A token this close to its `expires_at` is renewed before it is used: a
/// server may end a session once the token expires, so a session opened with
/// it would not last.
pub const TOKEN_EXPIRY_MARGIN_SECS: i64 = 60;

/// Whether a token with `expires_at` is within the margin of `now`.
fn expiring(expires_at: Option<i64>, now: i64) -> bool {
    expires_at.is_some_and(|at| at <= now.saturating_add(TOKEN_EXPIRY_MARGIN_SECS))
}

/// Runs `login` with the account's configured credential when it has one,
/// else with what `fetch` (its `auth::get_token` lookup) returns.
///
/// An access token from `fetch` is short-lived, and the store is expected to
/// renew it when asked. When a token is refused, or is within a minute of its
/// `expires_at`, `fetch` is asked once more and `login` runs with the answer
/// if it is a different OAuth token that has not expired. Otherwise a token that
/// is still valid is used for what it has left; a refused one returns the
/// refusal, and an expired one, which is never sent, fails with `code`.
/// Passwords and configured credentials are tried once.
pub async fn login_with_refresh<T, F, FFut, L, LFut>(
    account: &str,
    code: &str,
    configured: Option<Value>,
    fallback_username: Option<&str>,
    mut fetch: F,
    mut login: L,
) -> Result<T, Error>
where
    F: FnMut() -> FFut,
    FFut: Future<Output = Result<Value, Error>>,
    L: FnMut(Credential) -> LFut,
    LFut: Future<Output = Result<T, LoginError>>,
{
    let from_store = configured.is_none();
    let value = match configured {
        Some(value) => value,
        None => fetch().await?,
    };
    let cred = Credential::decode(&value, fallback_username)?;
    if !(from_store && cred.is_oauth()) {
        return login(cred).await.map_err(Error::from);
    }

    let refused = if cred.expiring(unix_now()) {
        tracing::info!(account = %account, "stored access token expires within a minute; asking for a fresh one");
        None
    } else {
        match login(cred.clone()).await {
            Ok(done) => return Ok(done),
            Err(LoginError::Failed(e)) => return Err(e),
            Err(LoginError::Refused(e)) => {
                tracing::info!(account = %account, error = %e, "access token refused; asking for a fresh one");
                Some(e)
            }
        }
    };

    // A failed second ask is no worse than no fresh token: the token in hand
    // may still work, and a refusal is the error worth returning.
    let fresh = match fetch().await {
        Ok(value) => Credential::decode(&value, fallback_username)
            .inspect_err(|e| {
                tracing::warn!(account = %account, error = %e, "auth::get_token answered with an unreadable credential");
            })
            .ok(),
        Err(e) => {
            tracing::warn!(account = %account, error = %e, "asking auth::get_token again failed");
            None
        }
    };
    let now = unix_now();
    // Only another token counts: a password answered on the second ask does
    // not turn a refused token login into a password login.
    if let Some(fresh) = fresh
        && fresh.is_oauth()
        && fresh.access_token() != cred.access_token()
        && !fresh.expired(now)
    {
        return login(fresh).await.map_err(Error::from);
    }
    tracing::info!(account = %account, "auth::get_token has no fresh access token");
    match refused {
        Some(e) => Err(e),
        None if !cred.expired(now) => login(cred).await.map_err(Error::from),
        None => Err(Error::Handler(
            json!({
                "code": code,
                "message": format!(
                    "the access token for `email::{account}` has expired and auth::get_token has no fresh one"
                ),
            })
            .to_string(),
        )),
    }
}

fn unix_now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn missing(field: &str) -> Error {
    Error::Handler(
        json!({"code": "E608", "message": format!("credential missing `{field}`")}).to_string(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::Authenticator;
    use base64::{Engine as _, engine::general_purpose::STANDARD as B64};

    fn code(err: Error) -> String {
        let Error::Handler(body) = err else {
            panic!("expected a handler error, got {err:?}");
        };
        serde_json::from_str::<Value>(&body).unwrap()["code"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn password_credentials_decode_as_before() {
        let api_key = json!({"type": "api_key", "username": "u", "password": "p"});
        let untyped = json!({"username": "u", "password": "p"});
        for value in [api_key, untyped] {
            assert_eq!(
                Credential::decode(&value, Some("ignored")).unwrap(),
                Credential::Password {
                    username: "u".into(),
                    password: "p".into()
                }
            );
        }
        let no_password = json!({"type": "api_key", "username": "u"});
        assert_eq!(
            code(Credential::decode(&no_password, Some("u")).unwrap_err()),
            "E608"
        );
    }

    #[test]
    fn oauth_credentials_decode_with_either_type_name() {
        for kind in ["oauth", "oauth2", "OAuth2"] {
            let value = json!({
                "type": kind,
                "username": "me@example.com",
                "access_token": "ya29.token",
                "expires_at": 1_900_000_000,
            });
            let cred = Credential::decode(&value, None).unwrap();
            assert!(cred.is_oauth());
            assert_eq!(cred.username(), "me@example.com");
            assert_eq!(cred.expires_at(), Some(1_900_000_000));
        }
    }

    #[test]
    fn oauth_username_falls_back_to_the_configured_one() {
        let value = json!({"type": "oauth", "access_token": "t"});
        let cred = Credential::decode(&value, Some("me@example.com")).unwrap();
        assert_eq!(cred.username(), "me@example.com");
        assert_eq!(cred.expires_at(), None);
        assert_eq!(code(Credential::decode(&value, None).unwrap_err()), "E608");
        let no_token = json!({"type": "oauth", "username": "u"});
        assert_eq!(
            code(Credential::decode(&no_token, None).unwrap_err()),
            "E608"
        );
    }

    #[test]
    fn debug_never_prints_the_secret() {
        let oauth = Credential::decode(
            &json!({"type": "oauth", "username": "u", "access_token": "SECRET-TOKEN"}),
            None,
        )
        .unwrap();
        let password =
            Credential::decode(&json!({"username": "u", "password": "SECRET-PASS"}), None).unwrap();
        assert!(!format!("{oauth:?}").contains("SECRET"));
        assert!(!format!("{password:?}").contains("SECRET"));
    }

    #[test]
    fn xoauth2_initial_response_is_the_documented_string() {
        let raw = xoauth2_initial_response(
            "someuser@example.com",
            "ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg",
        );
        assert_eq!(
            raw,
            "user=someuser@example.com\x01auth=Bearer ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg\x01\x01"
        );
        // Google's documented example, base64-encoded as it goes on the wire.
        assert_eq!(
            B64.encode(&raw),
            "dXNlcj1zb21ldXNlckBleGFtcGxlLmNvbQFhdXRoPUJlYXJlciB5YTI5LnZGOWRmdDRxbVRjMk52YjNSbGNrQmhkSFJoZG1semRHRXVZMjl0Q2cBAQ=="
        );
        // SMTP goes through lettre's own XOAUTH2; both sides must agree.
        let lettre = lettre::transport::smtp::authentication::Mechanism::Xoauth2
            .response(
                &lettre::transport::smtp::authentication::Credentials::new(
                    "someuser@example.com".into(),
                    "ya29.vF9dft4qmTc2Nvb3RlckBhdHRhdmlzdGEuY29tCg".into(),
                ),
                None,
            )
            .unwrap();
        assert_eq!(lettre, raw);
    }

    /// What one `login_with_refresh` run did.
    struct Run {
        result: Result<&'static str, Error>,
        asks: usize,
        tried: Vec<Credential>,
    }

    /// Runs `login_with_refresh` against a stub `auth::get_token` that
    /// answers with `stored` (one value per ask) and a login that answers with `outcomes` (one per attempt).
    async fn run(
        configured: Option<Value>,
        stored: Vec<Value>,
        outcomes: Vec<fn() -> LoginError>,
    ) -> Run {
        let asks = std::cell::Cell::new(0);
        let tried = std::cell::RefCell::new(Vec::new());
        let mut outcomes = outcomes.into_iter();
        let result = login_with_refresh(
            "acct",
            "E699",
            configured,
            Some("configured@example.com"),
            || {
                let value = stored[asks.get()].clone();
                asks.set(asks.get() + 1);
                // A stored `"unavailable"` stands for a failed call.
                std::future::ready(if value == "unavailable" {
                    Err(test_error("E606"))
                } else {
                    Ok(value)
                })
            },
            |cred| {
                tried.borrow_mut().push(cred);
                let outcome = outcomes.next();
                std::future::ready(match outcome {
                    Some(fail) => Err(fail()),
                    None => Ok("logged in"),
                })
            },
        )
        .await;
        Run {
            result,
            asks: asks.get(),
            tried: tried.into_inner(),
        }
    }

    fn tokens(tried: &[Credential]) -> Vec<&str> {
        tried.iter().filter_map(Credential::access_token).collect()
    }

    fn test_error(code: &str) -> Error {
        Error::Handler(json!({"code": code, "message": "from the test"}).to_string())
    }

    fn refused() -> LoginError {
        LoginError::Refused(test_error("REFUSED"))
    }

    fn failed() -> LoginError {
        LoginError::Failed(test_error("FAILED"))
    }

    fn token(t: &str) -> Value {
        json!({"type": "oauth", "username": "me@example.com", "access_token": t})
    }

    #[tokio::test]
    async fn a_refused_stored_token_is_fetched_again_once() {
        let run = run(None, vec![token("old"), token("new")], vec![refused]).await;
        assert_eq!(run.result.unwrap(), "logged in");
        assert_eq!(run.asks, 2);
        assert_eq!(tokens(&run.tried), ["old", "new"]);
    }

    #[tokio::test]
    async fn a_second_refusal_is_returned() {
        let run = run(
            None,
            vec![token("old"), token("new"), token("unused")],
            vec![refused, refused],
        )
        .await;
        assert!(run.result.is_err());
        assert_eq!((run.asks, run.tried.len()), (2, 2));
    }

    #[tokio::test]
    async fn a_password_on_the_second_ask_is_not_tried_after_a_refused_token() {
        let password = json!({"type": "api_key", "username": "u", "password": "p"});
        let run = run(None, vec![token("old"), password], vec![refused]).await;
        assert_eq!(
            code(run.result.unwrap_err()),
            "REFUSED",
            "the original refusal"
        );
        assert_eq!(run.asks, 2);
        assert_eq!(tokens(&run.tried), ["old"]);
        assert!(
            !run.tried
                .iter()
                .any(|c| matches!(c, Credential::Password { .. })),
            "no password login"
        );
    }

    #[tokio::test]
    async fn the_same_token_again_is_not_sent_again() {
        let run = run(None, vec![token("old"), token("old")], vec![refused]).await;
        assert_eq!(code(run.result.unwrap_err()), "REFUSED");
        assert_eq!((run.asks, run.tried.len()), (2, 1));
    }

    fn expiring_at(t: &str, at: i64) -> Value {
        json!({"type": "oauth", "username": "u", "access_token": t, "expires_at": at})
    }

    #[tokio::test]
    async fn an_expired_token_is_never_sent() {
        let renewed = run(None, vec![expiring_at("old", 1), token("new")], vec![]).await;
        assert_eq!(renewed.result.unwrap(), "logged in");
        assert_eq!(tokens(&renewed.tried), ["new"]);

        let stale = run(
            None,
            vec![expiring_at("old", 1), expiring_at("older", 2)],
            vec![],
        )
        .await;
        assert_eq!(code(stale.result.unwrap_err()), "E699");
        assert!(stale.tried.is_empty());
    }

    #[tokio::test]
    async fn a_token_about_to_expire_is_renewed_first() {
        let soon = unix_now() + 30;
        let renewed = run(None, vec![expiring_at("old", soon), token("new")], vec![]).await;
        assert_eq!(renewed.result.unwrap(), "logged in");
        assert_eq!((renewed.asks, tokens(&renewed.tried)), (2, vec!["new"]));

        // No fresh one: the old token is still valid, so it is used.
        let kept = run(
            None,
            vec![expiring_at("old", soon), expiring_at("old", soon)],
            vec![],
        )
        .await;
        assert_eq!(kept.result.unwrap(), "logged in");
        assert_eq!(tokens(&kept.tried), ["old"]);
    }

    #[tokio::test]
    async fn a_failed_second_ask_falls_back_like_no_fresh_token() {
        let soon = unix_now() + 30;
        let unavailable = json!("unavailable");
        // Near expiry and still valid: the token in hand is used.
        let kept = run(
            None,
            vec![expiring_at("old", soon), unavailable.clone()],
            vec![],
        )
        .await;
        assert_eq!(kept.result.unwrap(), "logged in");
        assert_eq!(tokens(&kept.tried), ["old"]);
        // Refused: the refusal is returned, not the failed call.
        let refusal = run(None, vec![token("old"), unavailable.clone()], vec![refused]).await;
        assert_eq!(code(refusal.result.unwrap_err()), "REFUSED");
        // An unreadable answer counts the same.
        let unreadable = json!({"type": "oauth", "username": "u"});
        let refusal = run(None, vec![token("old"), unreadable], vec![refused]).await;
        assert_eq!(code(refusal.result.unwrap_err()), "REFUSED");
        // Expired, and the second ask fails: the transport's code.
        let expired = run(None, vec![expiring_at("old", 1), unavailable], vec![]).await;
        assert_eq!(code(expired.result.unwrap_err()), "E699");
        assert!(expired.tried.is_empty());
    }

    #[test]
    fn decode_unwraps_a_nested_credential_and_float_expiry() {
        let nested = json!({"credential": {
            "type": "oauth", "username": "u", "access_token": "t", "expires_at": 1_900_000_000.5,
        }});
        let cred = Credential::decode(&nested, None).unwrap();
        assert_eq!(cred.expires_at(), Some(1_900_000_000));
    }

    #[tokio::test]
    async fn only_a_refused_stored_token_is_fetched_again() {
        let password = json!({"type": "api_key", "username": "u", "password": "p"});
        // A stored password, a configured password, and a token whose login
        // failed for another reason are each tried once.
        for (configured, stored, outcome) in [
            (None, password.clone(), refused as fn() -> LoginError),
            (Some(password.clone()), token("unused"), refused),
            (None, token("t"), failed),
        ] {
            let from_store = configured.is_none();
            let run = run(configured, vec![stored], vec![outcome]).await;
            assert!(run.result.is_err());
            assert_eq!(run.asks, usize::from(from_store));
            assert_eq!(run.tried.len(), 1);
        }
    }

    #[test]
    fn authenticator_answers_an_error_challenge_with_an_empty_line() {
        let mut auth = XOAuth2::new("u", "t");
        assert_eq!(auth.process(b""), "user=u\x01auth=Bearer t\x01\x01");
        assert_eq!(auth.process(br#"{"status":"400"}"#), "");
    }
}
