//! On a member's machine: signing in, and what this machine shows a team's
//! server from then on.
//!
//! The `oauth` worker does the sign-in, keeps its tokens and renews them. The
//! key a sign-in is tied to is this worker's: one for this machine, as a secret
//! that the `secrets` worker hands to it.
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, SecondsFormat, Utc};
use ed25519_dalek::SigningKey;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::{OidcError, codes};
use crate::proof;

/// The secret with this machine's private key.
pub const SECRET: &str = "IDENTITY_OIDC_MACHINE_KEY";
/// `identity` waits 15 seconds for an answer, and there are two calls in it.
const TIMEOUT_MS: u64 = 7_000;

#[derive(Serialize, JsonSchema)]
pub struct Token {
    pub token: String,
    /// RFC 3339.
    pub expires_at: String,
}

#[derive(Serialize, JsonSchema)]
pub struct SignIn {
    /// The team's server this is for. Go on only if it is the one you mean to
    /// join: it will know you by this account.
    pub server: String,
    /// Open it in a browser on this machine. The page names the provider: check
    /// that it is the one you know.
    pub url: String,
    /// RFC 3339. Until then the address works.
    pub expires_at: String,
}

/// What the `oauth` worker answers. Seconds since 1970 for `expires_at`.
#[derive(Deserialize)]
struct IdTokens {
    /// The newest.
    id_token: String,
    expires_at: i64,
    /// The one of the sign-in, tied to the key. Missing after a sign-in that
    /// was started without one.
    #[serde(default)]
    first_id_token: Option<String>,
}

#[derive(Deserialize)]
struct Started {
    url: String,
    expires_at: i64,
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// What the `oauth` worker's settings call the sign-in for a server.
pub fn sign_in_name(server: &str) -> String {
    format!("identity-oidc::{}", server.to_ascii_lowercase())
}

/// The name the `secrets` worker knows this worker by.
fn me() -> String {
    std::env::var("III_WORKER_NAME")
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| "identity-oidc".into())
}

async fn call(iii: &IIIClient, function_id: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        function_id: function_id.to_owned(),
        payload,
        action: None,
        timeout_ms: Some(TIMEOUT_MS),
    })
    .await
}

/// What an error is called. Its message could quote what was asked.
fn code(error: &Error) -> &str {
    match error {
        Error::Remote { code, .. } => code,
        Error::Timeout => "no answer in time",
        _ => "no answer",
    }
}

fn sign_in_first(server: &str) -> OidcError {
    OidcError::new(
        codes::SIGN_IN_REQUIRED,
        format!("sign in on this machine first: iii call identity-oidc::sign_in server={server}"),
    )
}

/// What `oauth` said no with, in the words `identity` knows from a provider.
/// Only its own word for "signed out" says that somebody is.
pub fn from_oauth(error: &Error, server: &str) -> OidcError {
    let code = code(error);
    if code == "NEEDS_SIGN_IN" {
        return sign_in_first(server);
    }
    // Its settings don't have this server's sign-in, or not for this worker.
    if ["UNKNOWN_TOKEN", "TOKEN_FORBIDDEN"].contains(&code) {
        let name = sign_in_name(server);
        return OidcError::new(
            codes::NOT_READY,
            format!(
                "the oauth worker's settings need a token {name} with readers: [identity-oidc]; see the README of identity-oidc"
            ),
        );
    }
    tracing::warn!(
        code,
        server,
        "the oauth worker did not do what it was asked"
    );
    OidcError::new(
        codes::OAUTH_UNAVAILABLE,
        format!("the oauth worker on this machine did not help ({code}); see its log"),
    )
}

fn unknown_answer() -> OidcError {
    OidcError::new(
        codes::OAUTH_UNAVAILABLE,
        "the oauth worker gave an unknown answer",
    )
}

/// Without serde's reason, which could quote a token.
fn read<T: DeserializeOwned>(answer: Value) -> Result<T, OidcError> {
    serde_json::from_value(answer).map_err(|_| unknown_answer())
}

fn at(seconds: i64) -> Result<DateTime<Utc>, OidcError> {
    DateTime::from_timestamp(seconds, 0).ok_or_else(unknown_answer)
}

/// A key as its secret holds it: the seed, base64url.
fn key_from(text: &str) -> Option<SigningKey> {
    let seed: [u8; 32] = URL_SAFE_NO_PAD.decode(text).ok()?.try_into().ok()?;
    Some(SigningKey::from_bytes(&seed))
}

fn cannot_keep(why: &str) -> OidcError {
    OidcError::new(
        codes::CANNOT_KEEP,
        format!(
            "the secrets worker did not keep or give this machine's key ({why}); see `iii call secrets::status`"
        ),
    )
}

/// This machine's key, if it ever got one.
async fn key(iii: &IIIClient) -> Result<Option<SigningKey>, OidcError> {
    let asked = json!({ "ref": format!("secret://{SECRET}") });
    match call(iii, "secrets::resolve", asked).await {
        Ok(answer) => match answer["value"].as_str().and_then(key_from) {
            Some(key) => Ok(Some(key)),
            // Never written over: somebody put something else there.
            None => Err(cannot_keep("it is no key")),
        },
        Err(error) if code(&error) == "SECRET_NOT_FOUND" => Ok(None),
        Err(error) => Err(cannot_keep(code(&error))),
    }
}

/// The same key at every sign-in, so that this machine stays one.
async fn key_or_new(iii: &IIIClient) -> Result<SigningKey, OidcError> {
    if let Some(key) = key(iii).await? {
        return Ok(key);
    }
    let new = proof::new_key()?;
    let asked = json!({
        "name": SECRET,
        "expected": null,
        "value": URL_SAFE_NO_PAD.encode(new.to_bytes()),
        "consumers": [me()],
    });
    match call(iii, "secrets::compare-and-set", asked).await {
        Ok(answer) if answer["swapped"] == true => Ok(new),
        // Another call was faster, and its key counts.
        Ok(_) => key(iii)
            .await?
            .ok_or_else(|| cannot_keep("it was not kept")),
        Err(error) => Err(cannot_keep(code(&error))),
    }
}

/// Starts a sign-in for `server` and answers where the person goes on. The
/// `oauth` worker keeps what comes of it.
pub async fn sign_in(iii: &IIIClient, server: &str) -> Result<SignIn, OidcError> {
    let server = server.trim().to_ascii_lowercase();
    let odd = |c: char| c.is_whitespace() || c.is_control() || "/#@?".contains(c);
    if server.is_empty() || server.contains(odd) {
        return Err(OidcError::new(
            codes::INVALID_REQUEST,
            "server is the host[:port] of the team's server, such as team.example.com",
        ));
    }
    let key = key_or_new(iii).await?;
    let asked = json!({
        "provider": sign_in_name(&server),
        "bind_key": proof::bind_key(&key.verifying_key()),
    });
    let started = call(iii, "auth::sign_in_for", asked)
        .await
        .map_err(|error| from_oauth(&error, &server))?;
    let started: Started = read(started)?;
    Ok(SignIn {
        server,
        url: started.url,
        expires_at: rfc3339(at(started.expires_at)?),
    })
}

/// The nonce of an ID token, unchecked. Only to tell this machine's person
/// what to do; the server checks it.
fn nonce_of(token: &str) -> Option<String> {
    let payload = URL_SAFE_NO_PAD.decode(token.split('.').nth(1)?).ok()?;
    let payload: Value = serde_json::from_slice(&payload).ok()?;
    payload["nonce"].as_str().map(str::to_owned)
}

/// What to show `server`, from the key and what `oauth` keeps for it.
pub fn show(
    key: &SigningKey,
    tokens: Value,
    server: &str,
    now: DateTime<Utc>,
) -> Result<Token, OidcError> {
    let tokens: IdTokens = read(tokens)?;
    let ends = at(tokens.expires_at)?;
    // Signed in without this key, or with another one: the server would refuse.
    let tied = proof::nonce(&key.verifying_key());
    let first = tokens
        .first_id_token
        .filter(|first| nonce_of(first).as_ref() == Some(&tied))
        .ok_or_else(|| sign_in_first(server))?;
    let (token, ends) = proof::show(key, &first, &tokens.id_token, server, now, ends);
    Ok(Token {
        token,
        expires_at: rfc3339(ends),
    })
}

/// What this machine shows `server` at its next hello.
pub async fn token(iii: &IIIClient, server: &str) -> Result<Token, OidcError> {
    let Some(key) = key(iii).await? else {
        return Err(sign_in_first(server));
    };
    // The field is called `provider`, and takes the name of the sign-in.
    let asked = json!({ "provider": sign_in_name(server) });
    let tokens = call(iii, "auth::get_id_token", asked)
        .await
        .map_err(|error| from_oauth(&error, server))?;
    show(&key, tokens, server, Utc::now())
}
