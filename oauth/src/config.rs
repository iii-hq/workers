//! The `oauth` settings: providers, tokens and who may read each. What is stored is [`OauthConfig`]; what the worker
//! goes by is [`Settings`], which exists only when every line of it holds.
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::callers::is_relay;
use crate::store::OWN_SECRETS;

pub const CONFIG_ID: &str = "oauth";
pub const CONFIG_NAME: &str = "OAuth";
pub const CONFIG_DESCRIPTION: &str =
    "Providers to sign in to, the tokens to keep, and the workers that may read each.";

/// The settings as they are stored. No `Debug`: a key somebody typed into `client_secret` would show.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct OauthConfig {
    /// Where a browser reaches iii's http worker, e.g. `https://iii.example.com`. Empty: `http://127.0.0.1` and the port
    /// it listens on.
    pub public_url: String,
    /// Whom to sign in to, by a name of your own.
    pub providers: BTreeMap<String, ProviderConfig>,
    /// The tokens, by the name workers ask for.
    pub tokens: BTreeMap<String, TokenConfig>,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderConfig {
    /// The provider's issuer, exactly as it writes it. Its description there names every other address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// Without an issuer: where the browser goes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub authorize_url: Option<String>,
    /// Without an issuer: where tokens come from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
    /// The app you registered with the provider.
    pub client_id: String,
    /// Its secret, as `secret://NAME` or `env://NAME`. Never the value.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// The method registered for this app. If omitted, use the provider's description.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token_endpoint_auth_method: Option<ClientAuth>,
    /// More for the address the browser goes to, e.g. `access_type: offline`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub authorize_params: BTreeMap<String, String>,
    pub grant: Grant,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ClientAuth {
    ClientSecretBasic,
    ClientSecretPost,
    None,
}

/// How a token is got.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Grant {
    /// A person signs in with a browser.
    #[default]
    AuthorizationCode,
    /// The app itself, without a person.
    ClientCredentials,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct TokenConfig {
    /// A name from `providers`.
    pub provider: String,
    /// The rights to ask for.
    pub scopes: Vec<String>,
    /// The workers that may read it. Empty: nobody.
    pub readers: Vec<String>,
}

impl OauthConfig {
    pub fn schema() -> Value {
        serde_json::to_value(schemars::schema_for!(Self)).expect("the schema serializes")
    }

    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("the settings serialize")
    }
}

/// Settings that hold.
#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// An origin, without a slash at the end. `None`: where the http worker listens on this machine.
    pub public_url: Option<String>,
    providers: BTreeMap<String, Arc<Provider>>,
    tokens: BTreeMap<String, Arc<Token>>,
}

#[derive(Debug, PartialEq)]
pub struct Provider {
    pub name: String,
    pub addresses: Addresses,
    pub client_id: String,
    /// A reference, never a value.
    pub client_secret: Option<String>,
    pub token_endpoint_auth_method: Option<ClientAuth>,
    pub authorize_params: BTreeMap<String, String>,
    pub grant: Grant,
    /// Stands for the addresses and the client id. A stored sign-in with another one counts no more.
    pub binding: String,
}

#[derive(Debug, PartialEq)]
pub enum Addresses {
    Issuer(String),
    Given { authorize: Option<Url>, token: Url },
}

#[derive(Debug, PartialEq)]
pub struct Token {
    pub name: String,
    pub provider: Arc<Provider>,
    pub scopes: Vec<String>,
    pub readers: Vec<String>,
    /// Stands for everything a request for this token depends on.
    pub key: String,
}

impl Settings {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let config: OauthConfig = serde_path_to_error::deserialize(value).map_err(|error| {
            // serde's own words quote the value.
            match error.path().to_string().as_str() {
                "." => "the settings don't match their schema".to_owned(),
                path => format!("{path} doesn't match the settings' schema"),
            }
        })?;
        let mut providers = BTreeMap::new();
        for (name, provider) in config.providers {
            let at = format!("providers.{name}");
            let provider = Provider::parse(&name, provider).map_err(|why| format!("{at}{why}"))?;
            providers.insert(name, Arc::new(provider));
        }
        let mut tokens = BTreeMap::new();
        for (name, token) in config.tokens {
            let at = format!("tokens.{name}");
            let token =
                Token::parse(&name, token, &providers).map_err(|why| format!("{at}{why}"))?;
            tokens.insert(name, Arc::new(token));
        }
        check_teams(&tokens)?;
        Ok(Self {
            public_url: public_url(&config.public_url)?,
            providers,
            tokens,
        })
    }

    pub fn provider(&self, name: &str) -> Option<&Arc<Provider>> {
        self.providers.get(name)
    }

    pub fn token(&self, name: &str) -> Option<&Arc<Token>> {
        self.tokens.get(name)
    }

    pub fn tokens(&self) -> impl Iterator<Item = &Arc<Token>> {
        self.tokens.values()
    }
}

/// What the address of a sign-in is made of. A setting that replaced one could send the code elsewhere, or switch a
/// check off.
const RESERVED_PARAMS: [&str; 12] = [
    "response_type",
    "response_mode",
    "client_id",
    "client_secret",
    "redirect_uri",
    "scope",
    "state",
    "nonce",
    "code_challenge",
    "code_challenge_method",
    "request",
    "request_uri",
];

impl Provider {
    fn parse(name: &str, config: ProviderConfig) -> Result<Self, String> {
        // The name is part of the address the browser comes back to.
        let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';
        if name.is_empty() || name.len() > 64 || !name.chars().all(plain) {
            return Err(
                ": a provider's name is 1 to 64 lower-case letters, digits, `-` and `_`".to_owned(),
            );
        }
        let given = |field: Option<String>| {
            field
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
        };
        let issuer = given(config.issuer);
        let authorize = given(config.authorize_url);
        let token = given(config.token_url);
        let person = config.grant == Grant::AuthorizationCode;
        let addresses = match (issuer, authorize, token) {
            (Some(issuer), None, None) => {
                let url = address(&issuer).map_err(|why| format!(".issuer {why}"))?;
                if url.query().is_some() {
                    return Err(".issuer can't have a query".to_owned());
                }
                Addresses::Issuer(issuer)
            }
            (Some(_), _, _) => {
                return Err(" takes either `issuer` or addresses of its own, not both".to_owned());
            }
            (None, authorize, Some(token)) => {
                if person && authorize.is_none() {
                    return Err(" needs `issuer`, or `authorize_url` with `token_url`".to_owned());
                }
                Addresses::Given {
                    authorize: authorize
                        .map(|text| address(&text))
                        .transpose()
                        .map_err(|why| format!(".authorize_url {why}"))?,
                    token: address(&token).map_err(|why| format!(".token_url {why}"))?,
                }
            }
            (None, _, None) => {
                return Err(" needs `issuer`, or an address for tokens (`token_url`)".to_owned());
            }
        };
        let client_id = config.client_id.trim().to_owned();
        if client_id.is_empty() {
            return Err(".client_id is missing".to_owned());
        }
        let client_secret = given(config.client_secret);
        match &client_secret {
            Some(reference) if !is_reference(reference) => {
                return Err(
                    ".client_secret must be `secret://NAME` or `env://NAME`, not the value itself: these settings are saved in a file"
                        .to_owned(),
                );
            }
            // It would send a sign-in it keeps to whatever address stands beside it.
            Some(reference) if reference.starts_with(&format!("secret://{OWN_SECRETS}")) => {
                return Err(format!(
                    ".client_secret can't be a secret of oauth's own (`{OWN_SECRETS}…`)"
                ));
            }
            None if !person => {
                return Err(".client_secret is needed for `client_credentials`".to_owned());
            }
            _ => {}
        }
        if let Some(method) = config.token_endpoint_auth_method
            && (method == ClientAuth::None) != client_secret.is_none()
        {
            return Err(
                ".token_endpoint_auth_method doesn't match the presence of a client_secret"
                    .to_owned(),
            );
        }
        if let Some(name) = config
            .authorize_params
            .keys()
            .find(|name| RESERVED_PARAMS.contains(&name.to_ascii_lowercase().as_str()))
        {
            return Err(format!(".authorize_params can't set `{name}`"));
        }
        let binding = match &addresses {
            Addresses::Issuer(issuer) => digest(&["issuer", issuer, &client_id]),
            Addresses::Given { authorize, token } => digest(&[
                "given",
                authorize.as_ref().map_or("", Url::as_str),
                token.as_str(),
                &client_id,
            ]),
        };
        Ok(Self {
            name: name.to_owned(),
            addresses,
            client_id,
            client_secret,
            token_endpoint_auth_method: config.token_endpoint_auth_method,
            authorize_params: config.authorize_params,
            grant: config.grant,
            binding,
        })
    }
}

impl Token {
    /// Whether signing in for it also says who signed in: OpenID Connect, with a person.
    pub fn has_identity(&self) -> bool {
        self.provider.grant == Grant::AuthorizationCode
            && self.scopes.iter().any(|scope| scope == "openid")
    }

    /// Whether it is there to join a team with.
    fn is_for_a_team(&self) -> bool {
        self.readers.iter().any(|reader| is_identity(reader))
    }

    fn parse(
        name: &str,
        config: TokenConfig,
        providers: &BTreeMap<String, Arc<Provider>>,
    ) -> Result<Self, String> {
        let one_word = |text: &str| {
            !text.is_empty() && !text.contains(|c: char| c.is_whitespace() || c.is_control())
        };
        if !one_word(name) || name.len() > 200 {
            return Err(": a token's name is one word of at most 200 characters".to_owned());
        }
        let provider = providers
            .get(config.provider.trim())
            .cloned()
            .ok_or(".provider names nothing in `providers`")?;
        if !config.scopes.iter().all(|scope| one_word(scope)) {
            return Err(".scopes: write each right on a line of its own".to_owned());
        }
        for reader in &config.readers {
            if !one_word(reader) {
                return Err(".readers: a worker's name is one word".to_owned());
            }
            if is_relay(reader) {
                return Err(format!(
                    ".readers can't have `{reader}`: it calls for others in its own name, so its agents and schedules would get the token"
                ));
            }
        }
        // A person's token and the app's own are two things, also at the same addresses.
        let grant = match provider.grant {
            Grant::AuthorizationCode => "person",
            Grant::ClientCredentials => "app",
        };
        let mut parts = vec![
            grant,
            provider.binding.as_str(),
            provider.client_secret.as_deref().unwrap_or(""),
            match provider.token_endpoint_auth_method {
                Some(ClientAuth::ClientSecretBasic) => "client_secret_basic",
                Some(ClientAuth::ClientSecretPost) => "client_secret_post",
                Some(ClientAuth::None) => "none",
                None => "",
            },
        ];
        parts.extend(config.scopes.iter().map(String::as_str));
        let key = digest(&parts);
        Ok(Self {
            name: name.to_owned(),
            provider,
            scopes: config.scopes,
            readers: config.readers,
            key,
        })
    }
}

/// One of the workers that take a person into a team: `identity`, or `identity-<provider>`.
fn is_identity(reader: &str) -> bool {
    reader == "identity" || reader.starts_with("identity-")
}

/// An ID token is made for a client id. So that a sign-in for something else, such as a mailbox, never brings one that a
/// team's server would take, the client id behind a team's token belongs to that token alone.
fn check_teams(tokens: &BTreeMap<String, Arc<Token>>) -> Result<(), String> {
    for token in tokens.values().filter(|token| token.is_for_a_team()) {
        let name = &token.name;
        if !token.readers.iter().all(|reader| is_identity(reader)) {
            return Err(format!(
                "tokens.{name}.readers: a token for `identity-…` has no other readers"
            ));
        }
        let shares = |other: &&Arc<Token>| {
            other.name != *name && other.provider.client_id == token.provider.client_id
        };
        if let Some(other) = tokens.values().find(shares) {
            return Err(format!(
                "tokens.{name}: `{}` has the same client_id. A token for `identity-…` needs one of its own",
                other.name
            ));
        }
    }
    Ok(())
}

/// Each part with its length before it: `ab`+`c` and `a`+`bc` are two things.
fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

/// Where tokens and codes may go: https, or http on this machine.
pub fn address(text: &str) -> Result<Url, &'static str> {
    let url = Url::parse(text.trim()).map_err(|_| "is not an address")?;
    let local = match url.host() {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => return Err("is not an address"),
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("must be https, or http on this machine");
    }
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err("can't have a user, a password or a fragment");
    }
    Ok(url)
}

fn public_url(text: &str) -> Result<Option<String>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let url = address(text).map_err(|why| format!("public_url {why}"))?;
    if url.path() != "/" || url.query().is_some() {
        return Err("public_url is an origin, without a path or a query".to_owned());
    }
    Ok(Some(url.origin().ascii_serialization()))
}

/// `secret://NAME` or `env://NAME`, with a name `secrets` takes.
fn is_reference(text: &str) -> bool {
    let Some(name) = text
        .strip_prefix("secret://")
        .or_else(|| text.strip_prefix("env://"))
    else {
        return false;
    };
    let mut chars = name.chars();
    name.len() <= 128
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// What this worker hands out. Said once, when it starts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum HandsOut {
    /// Access tokens and ID tokens.
    #[default]
    All,
    /// ID tokens only. For an engine on which another worker already answers `auth::get_token`.
    IdTokens,
}

impl HandsOut {
    /// A token nobody could get would be a sign-in kept for nothing.
    fn check(self, settings: &Settings) -> Result<(), String> {
        let useless = settings.tokens().find(|token| !token.has_identity());
        match useless {
            Some(token) if self == Self::IdTokens => Err(format!(
                "tokens.{}: this oauth hands out ID tokens only, so its provider needs a person to sign in, and its `scopes` need `openid`",
                token.name
            )),
            _ => Ok(()),
        }
    }
}

/// The settings in use: the last ones that held, and what is wrong with newer ones.
#[derive(Default)]
pub struct Live {
    hands_out: HandsOut,
    now: RwLock<Arc<Settings>>,
    problem: Mutex<Option<String>>,
}

impl Live {
    pub fn new(hands_out: HandsOut) -> Self {
        Self {
            hands_out,
            ..Self::default()
        }
    }

    pub fn hands_out(&self) -> HandsOut {
        self.hands_out
    }

    pub fn get(&self) -> Arc<Settings> {
        self.now
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn problem(&self) -> Option<String> {
        self.problem
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Goes by `value` from here on, if it holds.
    pub fn apply(&self, value: &Value) {
        let settings = Settings::parse(value).and_then(|settings| {
            self.hands_out.check(&settings)?;
            Ok(settings)
        });
        let problem = match settings {
            Ok(settings) => {
                *self.now.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(settings);
                None
            }
            Err(problem) => {
                tracing::warn!(%problem, "the oauth settings don't hold; keeping the last good ones");
                Some(problem)
            }
        };
        *self.problem.lock().unwrap_or_else(PoisonError::into_inner) = problem;
    }
}

#[cfg(test)]
mod tests;
