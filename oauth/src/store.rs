//! One vault secret for each token, which only `oauth` may read, kept by the `secrets` worker.
//!
//! What stands in it says for which provider's addresses and client id it is ([`Provider::binding`]): with others in the
//! settings it is no sign-in, and nothing in it is sent anywhere.
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use iii_sdk::errors::Error;
use iii_sdk::{CallRequest, IIIClient};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::config::Token;
use crate::error::Trouble;
use crate::provider::Answer;
use crate::secret::Secret;

/// The name `secrets` knows this worker by. Under another one (`III_WORKER_NAME`) it can keep no token.
const CONSUMER: &str = "oauth";
/// How the vault secrets of the tokens begin.
pub const OWN_SECRETS: &str = "OAUTH_";
const TIMEOUT_MS: u64 = 10_000;
const VERSION: u8 = 1;

/// How long before its end a token is renewed.
const EARLY: i64 = 120;
/// How long a token is taken for good when the provider doesn't say.
const UNKNOWN_LIFE: i64 = 300;

/// The `secrets` worker, as far as this one needs it.
#[async_trait::async_trait]
pub trait Vault: Send + Sync {
    /// The value behind `secret://NAME` or `env://NAME`; `None` without one.
    async fn read(&self, reference: &str) -> Result<Option<Secret>, Trouble>;
    /// Writes `name` if it still holds `expected` (`None`: nothing). `false`: it holds something else.
    async fn swap(
        &self,
        name: &str,
        expected: Option<&Secret>,
        value: &Secret,
    ) -> Result<bool, Trouble>;
    async fn delete(&self, name: &str) -> Result<(), Trouble>;
}

#[async_trait::async_trait]
impl Vault for IIIClient {
    async fn read(&self, reference: &str) -> Result<Option<Secret>, Trouble> {
        match ask(self, "secrets::resolve", json!({ "ref": reference })).await {
            Ok(answer) => match answer["value"].as_str() {
                Some(value) => Ok(Some(Secret::new(value))),
                None => Err(Trouble::SecretsUnavailable),
            },
            Err(Error::Remote { code, .. }) if code == "SECRET_NOT_FOUND" => Ok(None),
            Err(error) => Err(refused(&error)),
        }
    }

    async fn swap(
        &self,
        name: &str,
        expected: Option<&Secret>,
        value: &Secret,
    ) -> Result<bool, Trouble> {
        let payload = json!({
            "name": name,
            "expected": expected,
            "value": value,
            "consumers": [CONSUMER],
        });
        let answer = ask(self, "secrets::compare-and-set", payload)
            .await
            .map_err(|error| refused(&error))?;
        answer["swapped"]
            .as_bool()
            .ok_or(Trouble::SecretsUnavailable)
    }

    async fn delete(&self, name: &str) -> Result<(), Trouble> {
        ask(self, "secrets::delete", json!({ "name": name }))
            .await
            .map(|_| ())
            .map_err(|error| refused(&error))
    }
}

async fn ask(iii: &IIIClient, function: &str, payload: Value) -> Result<Value, Error> {
    iii.call(CallRequest {
        timeout_ms: Some(TIMEOUT_MS),
        ..CallRequest::new(function, payload)
    })
    .await
}

/// The code only: the words are another worker's.
fn refused(error: &Error) -> Trouble {
    match error {
        Error::Remote { code, .. } if code == "SECRET_FORBIDDEN" => Trouble::SecretTaken,
        _ => Trouble::SecretsUnavailable,
    }
}

/// The vault secret of a token: readable, and different for names that read alike.
pub fn secret_name(token: &str) -> String {
    let readable: String = token
        .chars()
        .take(60)
        .map(|c| match c.is_ascii_alphanumeric() {
            true => c.to_ascii_uppercase(),
            false => '_',
        })
        .collect();
    let digest = format!("{:x}", Sha256::digest(token.as_bytes()));
    format!("{OWN_SECRETS}{readable}_{}", &digest[..12])
}

/// What a worker gets: the short-lived token and its end, in Unix seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Access {
    pub token: Secret,
    pub expires_at: Option<i64>,
}

/// OpenID Connect's word for who signed in, made for the app with the provider's client id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct IdToken {
    pub token: Secret,
    /// Its own end, in Unix seconds. The access token has another.
    pub expires_at: i64,
}

impl IdToken {
    /// Reads its end. Nothing else in it is read or checked: whoever gets it does that. `None`: it isn't one.
    pub fn read(token: Secret) -> Option<Self> {
        #[derive(Deserialize)]
        struct Claims {
            /// May have a fraction (RFC 7519).
            exp: f64,
        }
        let Claims { exp } = claims(&token)?;
        Some(Self {
            expires_at: exp as i64,
            token,
        })
    }

    /// What it says, unchecked.
    pub fn claims<T: DeserializeOwned>(&self) -> Option<T> {
        claims(&self.token)
    }

    pub fn is_due(&self, now: i64) -> bool {
        self.expires_at <= now.saturating_add(EARLY)
    }

    pub fn is_alive(&self, now: i64) -> bool {
        self.expires_at > now
    }
}

/// What a worker gets of a sign-in's ID tokens.
#[derive(Clone, Debug, PartialEq)]
pub struct IdTokens {
    pub newest: IdToken,
    /// The one that carries the key of the sign-in, whatever its end.
    pub first: Option<Secret>,
}

fn claims<T: DeserializeOwned>(token: &Secret) -> Option<T> {
    let mut parts = token.expose().split('.');
    let (Some(_), Some(claims), Some(_), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).ok()?).ok()
}

/// The tokens of a sign-in.
#[derive(Clone, Serialize, Deserialize)]
pub struct Held {
    pub access_token: Secret,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    pub rights: Vec<String>,
    /// When the provider last gave a token.
    pub worked_at: i64,
    /// Only where the settings ask for `openid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<IdToken>,
    /// The one a sign-in with a key brought ([`crate::bound`]). It stays as long as the sign-in, also past its own end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_id_token: Option<Secret>,
    /// The last renewal brought no ID token, so another one is not tried for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gives_no_id_token: bool,
}

impl Held {
    /// `rights` and `refresh_token` are what holds when the provider says nothing of them.
    pub fn new(answer: Answer, rights: &[String], refresh_token: Option<Secret>, now: i64) -> Self {
        Self {
            access_token: answer.access_token,
            refresh_token: answer.refresh_token.or(refresh_token),
            expires_at: answer
                .expires_in
                .map(|life| now.saturating_add(i64::try_from(life).unwrap_or(i64::MAX))),
            rights: answer.scopes.unwrap_or_else(|| rights.to_vec()),
            worked_at: now,
            id_token: answer.id_token.and_then(IdToken::read),
            first_id_token: None,
            gives_no_id_token: false,
        }
    }

    /// What of the ID token is kept: nothing unless `token` asks for it, and after a renewal without a new one the one
    /// from `before`, which counts until its own end.
    pub fn for_token(mut self, token: &Token, before: Option<&Self>) -> Self {
        if !token.has_identity() {
            self.id_token = None;
            return self;
        }
        self.first_id_token = before.and_then(|before| before.first_id_token.clone());
        if self.id_token.is_none() {
            self.id_token = before.and_then(|before| before.id_token.clone());
            self.gives_no_id_token = true;
        }
        self
    }

    pub fn id_tokens(&self) -> Option<IdTokens> {
        Some(IdTokens {
            newest: self.id_token.clone()?,
            first: self.first_id_token.clone(),
        })
    }

    pub fn access(&self) -> Access {
        Access {
            token: self.access_token.clone(),
            expires_at: self.expires_at,
        }
    }

    /// It ends soon, or may have.
    pub fn is_due(&self, now: i64) -> bool {
        let end = self
            .expires_at
            .unwrap_or_else(|| self.worked_at.saturating_add(UNKNOWN_LIFE));
        end <= now.saturating_add(EARLY)
    }

    /// Nothing says that it has ended.
    pub fn is_alive(&self, now: i64) -> bool {
        self.expires_at.is_none_or(|end| end > now)
    }

    /// The rights of `asked` it lacks.
    pub fn missing(&self, asked: &[String]) -> Vec<String> {
        // Providers grant these and answer with other names, or none.
        const NEVER_NAMED: [&str; 4] = ["openid", "email", "profile", "offline_access"];
        asked
            .iter()
            .filter(|right| !NEVER_NAMED.contains(&right.as_str()))
            // GitHub puts commas between them.
            .filter(|right| {
                !self
                    .rights
                    .iter()
                    .any(|given| given == *right || given.split(',').any(|one| one == *right))
            })
            .cloned()
            .collect()
    }
}

/// What stands in the vault secret. No `Debug`.
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    version: u8,
    pub token: String,
    pub provider: String,
    pub binding: String,
    /// `None`: the sign-in has ended.
    pub held: Option<Held>,
}

impl Record {
    pub fn new(token: &Token, held: Held) -> Self {
        Self {
            version: VERSION,
            token: token.name.clone(),
            provider: token.provider.name.clone(),
            binding: token.provider.binding.clone(),
            held: Some(held),
        }
    }

    /// The record of the token `name`, whatever it is bound to.
    pub fn read(text: &Secret, name: &str) -> Option<Self> {
        let record: Self = serde_json::from_str(text.expose()).ok()?;
        (record.version == VERSION && record.token == name).then_some(record)
    }

    /// The tokens, if they are for this provider's addresses and client id.
    pub fn held_for(&self, token: &Token) -> Option<&Held> {
        self.held
            .as_ref()
            .filter(|_| self.binding == token.provider.binding)
    }

    pub fn with(&self, held: Option<Held>) -> Self {
        Self {
            held,
            ..self.clone()
        }
    }

    pub fn text(&self) -> Secret {
        Secret::new(serde_json::to_string(self).expect("a record serializes"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(expires_in: Option<u64>) -> Held {
        let answer = Answer {
            access_token: Secret::new("a"),
            refresh_token: None,
            expires_in,
            scopes: None,
            id_token: None,
        };
        Held::new(
            answer,
            &["mail".into(), "offline_access".into()],
            Some(Secret::new("r")),
            1_000,
        )
    }

    #[test]
    fn a_vault_name_is_readable_and_nobody_elses() {
        let name = secret_name("email::support");
        assert!(name.starts_with("OAUTH_EMAIL__SUPPORT_"), "{name}");
        assert_ne!(name, secret_name("email__support"));
        for token in ["a::b", "é/ü", &"x".repeat(200)] {
            let name = secret_name(token);
            assert!(name.len() <= 128, "{name}");
            assert!(
                name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{name}"
            );
        }
    }

    #[test]
    fn o20_a_token_is_due_two_minutes_before_its_end() {
        let held = grant(Some(3_600));
        assert_eq!(held.expires_at, Some(4_600));
        assert!(!held.is_due(4_479));
        assert!(held.is_due(4_480));
        assert!(held.is_alive(4_599));
        assert!(!held.is_alive(4_600));
        let unknown = grant(None);
        assert!(!unknown.is_due(1_100));
        assert!(unknown.is_due(1_200));
        assert!(unknown.is_alive(9_999));
        assert_eq!(grant(Some(u64::MAX)).expires_at, Some(i64::MAX));
    }

    #[test]
    fn o16_missing_rights_are_named() {
        let mut held = grant(None);
        let asked: Vec<String> = ["mail", "files", "openid"].map(String::from).into();
        assert_eq!(held.missing(&asked), ["files"]);
        held.rights = vec!["mail,files".into()];
        assert!(held.missing(&asked).is_empty());
    }

    #[test]
    fn an_id_token_is_read_for_its_end_only() {
        let made = |claims: &str| {
            let claims = URL_SAFE_NO_PAD.encode(claims);
            IdToken::read(Secret::new(format!("e30.{claims}.c2ln")))
        };
        let id_token = made(r#"{"exp":1000,"sub":"ana"}"#).unwrap();
        assert!(id_token.is_alive(999) && !id_token.is_alive(1_000));
        assert!(!id_token.is_due(879) && id_token.is_due(880));
        assert_eq!(made(r#"{"exp":1000.9}"#).unwrap().expires_at, 1_000);
        for odd in ["{}", r#"{"exp":"1000"}"#, "no claims"] {
            assert_eq!(made(odd), None, "{odd}");
        }
        for odd in ["", "a.b", "a.b.c", "a.b.c.d.e"] {
            assert_eq!(IdToken::read(Secret::new(odd)), None, "{odd}");
        }
    }

    #[test]
    fn a_sign_in_saved_before_there_were_id_tokens_still_counts() {
        let old = r#"{"access_token":"a","rights":["mail"],"worked_at":5}"#;
        let held: Held = serde_json::from_str(old).unwrap();
        assert!(held.id_token.is_none() && !held.gives_no_id_token);
        assert_eq!(serde_json::to_string(&held).unwrap(), old);
    }

    #[test]
    fn a_renewal_without_a_new_renewal_token_keeps_the_old_one() {
        assert!(grant(None).refresh_token.unwrap().is("r"));
    }
}
