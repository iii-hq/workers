//! The functions a provider of the `identity` worker has, and the sign-in.
//!
//! - **On the team's engine**, [`VERIFY_ID`] says who showed it something. It
//!   asks the provider for nothing but its public keys.
//! - **On a member's machine**, [`SIGN_IN_ID`] signs the person in for one
//!   server, and [`TOKEN_ID`] gives what this machine shows it: see
//!   [`crate::member`]. There are no settings for this worker there.
//!
//! Requests are parsed here and not by the SDK: serde's errors quote what they
//! were given, which is a person's token.
use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use chrono::{DateTime, SecondsFormat, Utc};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::callers::{only_identity, persons_only};
use crate::config::{OidcConfig, Rules};
use crate::error::{OidcError, codes};
use crate::member::{self, SignIn, Token};
use crate::proof::{self, Shown};
use crate::provider::Provider;
use crate::ties::{Tie, Ties};
use crate::token::{self, Problem, Verified};

pub const VERIFY_ID: &str = "identity-oidc::verify";
pub const TOKEN_ID: &str = "identity-oidc::token";
pub const SIGN_IN_ID: &str = "identity-oidc::sign_in";

#[derive(Deserialize, JsonSchema)]
pub struct VerifyRequest {
    /// What `identity-oidc::token` gave on the machine that shows it.
    pub token: String,
    /// `host[:port]` of the team's server, from its own settings.
    pub audience: String,
}

/// Whose token it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Account {
    /// The person's id at the provider.
    pub subject: String,
    /// Their short name there, without the domain of an email address.
    pub handle: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    /// The fingerprint of that machine's key.
    pub machine: String,
    /// They are in one of `admin_groups`.
    pub admin: bool,
    /// RFC 3339.
    pub expires_at: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct TokenRequest {
    /// `host[:port]` of the team's server.
    pub audience: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct SignInRequest {
    /// `host[:port]` of the team's server, as `identity::join` gets it in `url`.
    pub server: String,
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn account(person: Verified, shown: &Shown<'_>) -> Account {
    Account {
        subject: person.subject,
        handle: person.handle,
        display_name: person.name,
        avatar_url: person.picture,
        machine: shown.machine.clone(),
        admin: person.admin,
        expires_at: rfc3339(person.expires_at.min(shown.ends)),
    }
}

/// Who showed `text` to `server`, by `rules`. Asks the provider again for its
/// keys when an ID token is signed with one that isn't among them.
pub async fn verify(
    rules: &Rules,
    provider: &Provider,
    ties: &Ties,
    text: &str,
    server: &str,
) -> Result<Account, OidcError> {
    let refuse = |why| match token::refused(why) {
        Problem::Refused(error) => error,
        _ => unreachable!("refused() refuses"),
    };
    let now = Utc::now();
    let shown = proof::read(text, server, now).map_err(refuse)?;
    // Whether the provider was asked since this came, and why it isn't good yet.
    let (mut asked, mut unknown) = (false, false);
    for renew in [false, true] {
        let (keys, newer) = provider.keys(&rules.issuer, renew).await?;
        asked |= newer;
        let person = match token::check(shown.newest, &keys, rules, &shown.nonce) {
            Ok(person) => person,
            Err(Problem::Refused(error)) => return Err(error),
            Err(problem) => {
                unknown = matches!(problem, Problem::UnknownKey);
                continue;
            }
        };
        let tie = Tie {
            issuer: rules.issuer.clone(),
            client_id: rules.client_id.clone(),
            subject: person.subject.clone(),
            machine: shown.machine.clone(),
        };
        match token::sign_in(shown.first, &keys, rules, &shown.nonce) {
            Ok(subject) if subject == person.subject => {}
            Ok(_) => return Err(refuse("the two ID tokens are of two people")),
            // The provider doesn't list that key any more. This tie was checked
            // while it did.
            Err(Problem::UnknownKey) if renew && ties.knows(&tie, now.timestamp()) => {}
            Err(Problem::Refused(error)) => return Err(error),
            Err(problem) => {
                unknown = matches!(problem, Problem::UnknownKey);
                continue;
            }
        }
        ties.used(tie, now.timestamp());
        return Ok(account(person, &shown));
    }
    // It may be a new one of the provider's, which was asked too short a time ago
    // or doesn't answer. `identity` takes NOT_A_MEMBER for a no.
    if unknown && !asked {
        tracing::info!("token refused for now: signed with a key that isn't known yet");
        return Err(OidcError::new(
            codes::PROVIDER_UNAVAILABLE,
            "the key of this sign-in isn't known yet; try again in a minute",
        ));
    }
    tracing::info!("token refused: not signed with a key the provider lists");
    Err(OidcError::new(
        codes::NOT_A_MEMBER,
        "the provider doesn't list the key of this sign-in; sign in again on that machine",
    ))
}

pub struct Ctx {
    rules: RwLock<Result<Rules, String>>,
    /// The settings could not be read, so nobody gets in until they are.
    unread: AtomicBool,
    provider: Provider,
    ties: Ties,
}

impl Ctx {
    /// `ties`: the file that remembers who signed in on which machine.
    pub fn new(config: Result<OidcConfig, String>, ties: PathBuf) -> anyhow::Result<Self> {
        let ctx = Self {
            rules: RwLock::new(Err("not read yet".to_owned())),
            unread: AtomicBool::new(true),
            provider: Provider::new()?,
            ties: Ties::new(ties),
        };
        ctx.apply(config);
        Ok(ctx)
    }

    /// Settings that can't be read let nobody in, instead of leaving the last
    /// ones in force: they may have been changed to keep somebody out.
    pub fn apply(&self, config: Result<OidcConfig, String>) {
        let unread = config.is_err();
        let rules = config.and_then(|config| config.rules());
        match &rules {
            Ok(rules) => tracing::info!(
                issuer = rules.issuer,
                client_id = rules.client_id,
                "people can come in with an account"
            ),
            Err(why) => tracing::info!(why, "nobody comes in with an account"),
        }
        self.unread.store(unread, Ordering::SeqCst);
        *self.rules.write().unwrap_or_else(|held| held.into_inner()) = rules;
    }

    pub fn unread(&self) -> bool {
        self.unread.load(Ordering::SeqCst)
    }

    fn rules(&self) -> Result<Rules, OidcError> {
        let rules = self.rules.read().unwrap_or_else(|held| held.into_inner());
        rules.clone().map_err(|why| {
            tracing::warn!(why, "nobody comes in with an account");
            OidcError::new(
                codes::NOT_READY,
                "signing in with an account is not set up on the team's server",
            )
        })
    }

    pub async fn verify(&self, request: VerifyRequest) -> Result<Account, OidcError> {
        let rules = self.rules()?;
        let account = verify(
            &rules,
            &self.provider,
            &self.ties,
            &request.token,
            &request.audience,
        )
        .await?;
        // The settings may have changed while this waited for the provider.
        if self.rules()? != rules {
            return Err(OidcError::new(
                codes::NOT_READY,
                "the sign-in settings have just changed; try again",
            ));
        }
        Ok(account)
    }
}

pub fn register(iii: &Arc<IIIClient>, ctx: &Arc<Ctx>) {
    let internal = || json!({ "internal": true, "trace_hidden": true });
    let (engine, ctx) = (iii.clone(), ctx.clone());
    register_fn::<VerifyRequest, Account, _, _>(
        iii,
        VERIFY_ID,
        "Internal, for the identity worker on a team's server: who showed it this, when the person signed in at the configured provider for this server and may come in. NOT_A_MEMBER: nobody who may.",
        internal(),
        move |request| {
            let (engine, ctx) = (engine.clone(), ctx.clone());
            async move {
                only_identity(&engine).await?;
                ctx.verify(parse_request(request)?).await
            }
        },
    );
    let engine = iii.clone();
    register_fn::<TokenRequest, Token, _, _>(
        iii,
        TOKEN_ID,
        "Internal, for the identity worker on a member's machine: what this machine shows the team's server at audience, and no other. It counts for five minutes at most. SIGN_IN_REQUIRED: nobody is signed in for that server.",
        internal(),
        move |request| {
            let engine = engine.clone();
            async move {
                only_identity(&engine).await?;
                let request: TokenRequest = parse_request(request)?;
                member::token(&engine, &request.audience).await
            }
        },
    );
    let engine = iii.clone();
    register_fn::<SignInRequest, SignIn, _, _>(
        iii,
        SIGN_IN_ID,
        "Sign in for a team's server with your account, on your own machine: open the url it answers, check the server and the provider the page names, and then call identity::join with the server's url. People only.",
        json!({ "title": "Sign in for a team's server" }),
        move |request| {
            let engine = engine.clone();
            async move {
                persons_only()?;
                let request: SignInRequest = parse_request(request)?;
                member::sign_in(&engine, &request.server).await
            }
        },
    );
}

fn register_fn<Req, Resp, F, Fut>(
    iii: &IIIClient,
    id: &'static str,
    description: &'static str,
    metadata: Value,
    handler: F,
) where
    Req: JsonSchema,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Value) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Resp, OidcError>> + Send + 'static,
{
    let handler = Arc::new(handler);
    let schema = |schema| serde_json::to_value(schema).expect("schema serializes");
    iii.register_function(
        id,
        RegisterFunction::new_async(move |payload: Value| {
            let handler = handler.clone();
            async move { Ok::<Resp, Error>(handler(payload).await?) }
        })
        .description(description)
        .request_format(schema(schemars::schema_for!(Req)))
        .response_format(schema(schemars::schema_for!(Resp)))
        // They carry tokens.
        .observable(false)
        .metadata(metadata),
    );
}

pub fn parse_request<T: DeserializeOwned>(payload: Value) -> Result<T, OidcError> {
    serde_json::from_value(payload).map_err(|_| {
        OidcError::new(
            codes::INVALID_REQUEST,
            "the request does not match the function's schema",
        )
    })
}
