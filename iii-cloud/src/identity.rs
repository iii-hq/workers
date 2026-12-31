//! `identity-iii-cloud::*`: iii cloud as a provider of the `identity` worker, so a team's server that runs on a
//! computer of iii cloud knows its members by their accounts, without an invite.
//!
//! - **On the member's machine**, [`TOKEN_ID`] asks iii cloud, as the person signed in here, for a token made for the
//!   one computer at `audience` (`POST /identity-tokens`). The session itself never leaves for a computer. The
//!   computer's door takes the same token, so it opens the connection too. It is kept until shortly before it runs
//!   out: who asks for it does so at every hello. [`SERVERS_ID`] says which computers that person may open, so that
//!   they find a team there without knowing its address.
//! - **On the server**, [`VERIFY_ID`] reads the token with the keys iii cloud publishes. It needs no sign-in, and asks
//!   iii cloud for nothing but the keys.
//!
//! Only the worker `identity` is answered here: `identity::token` decides which workers get a token. That keeps them
//! from workers that have no use for one. It is no wall against a worker that means harm: whoever may call
//! `iii-cloud::api::write` acts as the person at iii cloud already, this route included.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use iii_sdk::errors::Error;
use iii_sdk::{IIIClient, RegisterFunction};
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cloud::Req;
use crate::ctx::Ctx;
use crate::error::{CloudError, Res};
use crate::functions::{parse_request, schema_of};
use crate::power::Caller;
use crate::types::Method;

pub const TOKEN_ID: &str = "identity-iii-cloud::token";
pub const VERIFY_ID: &str = "identity-iii-cloud::verify";
pub const SERVERS_ID: &str = "identity-iii-cloud::servers";

/// The one worker that calls these.
const IDENTITY: &str = "identity";

/// iii cloud looked, and the answer is no.
pub const REFUSED: &str = "NOT_A_MEMBER";
/// The code iii cloud says no with, as [`crate::cloud::cloud_error`] shows it.
const NOT_FOUND: &str = "(NOT_FOUND)";
/// What an iii cloud from before these tokens says of the route, with the same status and code.
const NO_ROUTE: &str = "No such API endpoint.";
/// The person of this machine has to sign in to iii cloud.
pub const SIGN_IN_REQUIRED: &str = "SIGN_IN_REQUIRED";

/// The `typ` of these tokens: iii cloud signs others with the same key.
const TYP: &str = "computer-identity";
/// A token this close to its end is replaced.
const RENEW_BEFORE: TimeDelta = TimeDelta::seconds(120);
/// How far behind iii cloud's this machine's clock may be.
const CLOCK_SKEW: i64 = 60;
/// How long the keys are used before they are read again.
const KEYS_LAST_SECS: u64 = 3600;
/// And how soon at the earliest: a forged token names whatever key it wants.
const KEYS_REST_SECS: u64 = 30;
/// The identity worker waits 15 seconds for an answer.
const KEYS_TIMEOUT: Duration = Duration::from_secs(10);
/// How long one team has to say its computers, so that it keeps nobody from the others.
const TEAM_WAIT: Duration = Duration::from_secs(5);
/// More than iii cloud ever puts in one.
const MAX_TOKEN: usize = 8 << 10;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TokenRequest {
    /// `host[:port]` of the team's server.
    pub audience: String,
}

#[derive(Clone, Serialize, JsonSchema)]
pub struct Token {
    pub token: String,
    /// RFC 3339.
    pub expires_at: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ServersRequest {}

/// A computer the person may open and that runs now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Server {
    /// Of its engine.
    pub url: String,
    pub name: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Servers {
    pub servers: Vec<Server>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyRequest {
    pub token: String,
    /// `host[:port]` of the team's server, as its members reach it.
    pub audience: String,
}

/// Whose token it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Account {
    /// The person's id at iii cloud.
    pub subject: String,
    /// Their GitHub login, or their name when they have none.
    pub handle: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    /// The sign-in of the machine the token is of: the same in each of its tokens.
    pub machine: String,
    /// They made the computer, or are an Owner or an Admin of its team.
    pub admin: bool,
    /// RFC 3339.
    pub expires_at: String,
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: String,
    sub: String,
    exp: i64,
    nbf: i64,
    machine: String,
    handle: Option<String>,
    name: Option<String>,
    picture: Option<String>,
    #[serde(default)]
    admin: bool,
}

/// A token of this machine, and what it was asked with.
struct Kept {
    credential: String,
    cloud_url: String,
    token: Token,
    renew_at: DateTime<Utc>,
}

/// The keys iii cloud signs with, by their id.
#[derive(Default)]
struct Keys {
    cloud_url: String,
    by_id: HashMap<String, Vec<u8>>,
    read_at: Option<Instant>,
    /// The last time they were asked for, and whether they came.
    asked_at: Option<(Instant, bool)>,
}

pub struct Provider {
    ctx: Arc<Ctx>,
    tokens: Mutex<HashMap<String, Kept>>,
    keys: tokio::sync::Mutex<Keys>,
}

fn refused(message: impl Into<String>) -> CloudError {
    CloudError::new(REFUSED, message)
}

fn sign_in(why: &str) -> CloudError {
    CloudError::new(
        SIGN_IN_REQUIRED,
        format!("{why} Sign in on the iii cloud screen of this machine."),
    )
}

fn signed_out(error: CloudError) -> CloudError {
    match error.code.as_str() {
        "NOT_CONNECTED" => sign_in("This machine is not signed in to iii cloud."),
        _ => error,
    }
}

/// Those of a team's computers that the person may open and that run now: the others do not answer.
fn open_ones(list: &Value) -> Vec<Server> {
    let row = |computer: &Value| {
        let text = |field: &str| computer[field].as_str().map(str::to_string);
        (computer["state"] == "running" && computer["can"]["open"] == true).then_some(())?;
        Some(Server {
            url: text("engine_url")?,
            name: text("name")?,
        })
    };
    let rows = list["computers"].as_array().into_iter().flatten();
    rows.filter_map(row).collect()
}

fn rfc3339(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl Provider {
    pub fn new(ctx: Arc<Ctx>) -> Self {
        Self {
            ctx,
            tokens: Mutex::default(),
            keys: tokio::sync::Mutex::default(),
        }
    }

    /// The sign-in of this machine's person.
    async fn session(&self) -> Res<String> {
        match self.ctx.credential().await.map_err(signed_out)? {
            credential if credential.method == Method::Browser => Ok(credential.token),
            _ => Err(sign_in(
                "This machine uses an API key of iii cloud, which is of an environment and says nobody's name.",
            )),
        }
    }

    /// The computers this person may open, of all their teams. One team that does not say hides no other.
    pub async fn servers(&self) -> Res<Servers> {
        self.session().await?;
        let me = self.ctx.call(&Req::get("/me")).await.map_err(signed_out)?;
        let teams = me["teams"].as_array().into_iter().flatten();
        let asks = teams.filter_map(|team| team["id"].as_str()).map(|team| {
            let ask = Req::get(format!("/teams/{team}/computers"));
            async move {
                let late = || CloudError::new("CLOUD_ERROR", "iii cloud took too long to answer.");
                let answer = tokio::time::timeout(TEAM_WAIT, self.ctx.call(&ask)).await;
                answer.unwrap_or_else(|_| Err(late()))
            }
        });
        let mut servers = Vec::new();
        let mut failed = None;
        for answer in futures_util::future::join_all(asks).await {
            match answer {
                Ok(list) => servers.extend(open_ones(&list)),
                Err(error) => {
                    tracing::warn!(code = error.code, "a team did not say its computers");
                    failed = Some(error);
                }
            }
        }
        match failed {
            Some(error) if servers.is_empty() => Err(signed_out(error)),
            _ => Ok(Servers { servers }),
        }
    }

    /// Who this person is, for the computer at `audience` and nobody else.
    pub async fn token(&self, request: TokenRequest) -> Res<Token> {
        let audience = request.audience.to_ascii_lowercase();
        let credential = self.session().await?;
        let cloud_url = self.ctx.config().await.cloud_url.clone();
        if let Some(kept) = self.tokens.lock().unwrap().get(&audience)
            && kept.credential == credential
            && kept.cloud_url == cloud_url
            && kept.renew_at > Utc::now()
        {
            return Ok(kept.token.clone());
        }
        let asked = Utc::now();
        let answer = self
            .ctx
            .call(&Req::post(
                "/identity-tokens",
                json!({ "audience": audience }),
            ))
            .await
            .map_err(|error| match error.status {
                Some(404) if error.message.contains(NO_ROUTE) => CloudError::new(
                    "CLOUD_ERROR",
                    "This iii cloud does not say who its people are to a computer yet.",
                ),
                // Any other 404, such as a proxy's page, says nothing about the person.
                Some(404) if error.message.contains(NOT_FOUND) => refused(format!(
                    "This iii cloud account can open no computer at {audience}. Ask who made it to share it with the team, or an admin of this team for an invite."
                )),
                _ => signed_out(error),
            })?;
        let (Some(token), Some(seconds)) =
            (answer["token"].as_str(), answer["expires_in"].as_i64())
        else {
            return Err(CloudError::new(
                "CLOUD_ERROR",
                "iii cloud answered without a token.",
            ));
        };
        let ends = asked + TimeDelta::seconds(seconds.clamp(0, 86_400));
        let token = Token {
            token: token.to_string(),
            expires_at: rfc3339(ends),
        };
        let mut tokens = self.tokens.lock().unwrap();
        tokens.retain(|_, kept| kept.renew_at > asked);
        tokens.insert(
            audience,
            Kept {
                credential,
                cloud_url,
                token: token.clone(),
                renew_at: ends - RENEW_BEFORE,
            },
        );
        Ok(token)
    }

    /// Whose token this is, when iii cloud made it for `audience` and it did not run out.
    pub async fn verify(&self, request: VerifyRequest) -> Res<Account> {
        let not_one = || refused("This is no identity token of iii cloud.");
        let token = Some(request.token.as_str()).filter(|token| token.len() <= MAX_TOKEN);
        let (input, signature) = token.and_then(|t| t.rsplit_once('.')).ok_or_else(not_one)?;
        let (header, claims) = input.split_once('.').ok_or_else(not_one)?;
        let header: Value = part(header).ok_or_else(not_one)?;
        let (Some(kid), Some("ES256"), Some(TYP)) = (
            header["kid"].as_str(),
            header["alg"].as_str(),
            header["typ"].as_str(),
        ) else {
            return Err(not_one());
        };
        let signature = URL_SAFE_NO_PAD.decode(signature).map_err(|_| not_one())?;
        let cloud_url = self.ctx.config().await.cloud_url.clone();
        let key = self.key(&cloud_url, kid).await?;
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, key)
            .verify(input.as_bytes(), &signature)
            .map_err(|_| not_one())?;
        let claims: Claims = part(claims).ok_or_else(not_one)?;
        if claims.iss != cloud_url.trim_end_matches('/') {
            return Err(not_one());
        }
        if !claims.aud.eq_ignore_ascii_case(&request.audience) {
            return Err(refused(format!(
                "This token is for {}, and this team's server is {}.",
                claims.aud, request.audience
            )));
        }
        let now = Utc::now().timestamp();
        let ends = DateTime::from_timestamp(claims.exp, 0).ok_or_else(not_one)?;
        if claims.exp <= now || claims.nbf > now + CLOCK_SKEW {
            return Err(refused(
                "This token ran out, or the clock of this server is wrong.",
            ));
        }
        let handle = [&claims.handle, &claims.name]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty());
        Ok(Account {
            handle: handle.map_or_else(|| "member".to_string(), Clone::clone),
            subject: claims.sub,
            display_name: claims.name,
            avatar_url: claims.picture,
            machine: claims.machine,
            admin: claims.admin,
            expires_at: rfc3339(ends),
        })
    }

    /// The key `kid`. That iii cloud does not list it is no answer about the person: after a change of the key, their
    /// machine holds a token of the old one until it renews it.
    async fn key(&self, cloud_url: &str, kid: &str) -> Res<Vec<u8>> {
        let mut keys = self.keys.lock().await;
        if keys.cloud_url != cloud_url {
            *keys = Keys {
                cloud_url: cloud_url.to_string(),
                ..Keys::default()
            };
        }
        let since = |at: Instant, secs: u64| at.elapsed() >= self.ctx.secs(secs);
        let old = keys.read_at.is_none_or(|at| since(at, KEYS_LAST_SECS));
        let rested = keys
            .asked_at
            .is_none_or(|(at, _)| since(at, KEYS_REST_SECS));
        if (old || !keys.by_id.contains_key(kid)) && rested {
            let read = self.read_keys(cloud_url).await;
            keys.asked_at = Some((Instant::now(), read.is_some()));
            if let Some(read) = read {
                keys.by_id = read;
                keys.read_at = Some(Instant::now());
            }
        }
        match keys.by_id.get(kid) {
            Some(key) => Ok(key.clone()),
            None if keys.asked_at.is_some_and(|(_, came)| came) => Err(CloudError::new(
                "UNKNOWN_KEY",
                "iii cloud does not list the key this token is signed with. If it changed its key, the machine that sent it has a new token in a few minutes.",
            )),
            None => Err(CloudError::new(
                "CLOUD_UNREACHABLE",
                "iii cloud did not say which keys it signs with.",
            )),
        }
    }

    async fn read_keys(&self, cloud_url: &str) -> Option<HashMap<String, Vec<u8>>> {
        let url = format!("{}/.well-known/jwks.json", cloud_url.trim_end_matches('/'));
        let answer = self.ctx.http.get(url).timeout(KEYS_TIMEOUT).send();
        let answer = answer.await.ok()?.error_for_status().ok()?;
        let body: Value = answer.json().await.ok()?;
        let key = |jwk: &Value| {
            if jwk["kty"] != "EC" || jwk["crv"] != "P-256" {
                return None;
            }
            let mut point = vec![4];
            for side in ["x", "y"] {
                let side = URL_SAFE_NO_PAD.decode(jwk[side].as_str()?).ok()?;
                point.extend(Some(side).filter(|side| side.len() == 32)?);
            }
            Some((jwk["kid"].as_str()?.to_string(), point))
        };
        Some(body["keys"].as_array()?.iter().filter_map(key).collect())
    }
}

fn part<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_slice(&URL_SAFE_NO_PAD.decode(text).ok()?).ok()
}

/// Refuses whoever is not the worker `identity`, an agent above all.
pub fn only_identity(caller: &Caller) -> Res<()> {
    match caller {
        Caller::Other(Some(name)) if name == IDENTITY => Ok(()),
        _ => Err(CloudError::new(
            "NOT_ALLOWED",
            "Only the identity worker calls this: ask identity::token or identity::verify.",
        )),
    }
}

fn add<Request, Answer, F, Fut>(
    iii: &IIIClient,
    ctx: &Arc<Ctx>,
    id: &'static str,
    description: &'static str,
    handler: F,
) where
    Request: DeserializeOwned + JsonSchema + Send + 'static,
    Answer: Serialize + JsonSchema + Send + 'static,
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Res<Answer>> + Send + 'static,
{
    let ctx = ctx.clone();
    let handler = Arc::new(handler);
    let schema = |schema| serde_json::to_value(schema).expect("schema serializes");
    iii.register_function(
        id,
        RegisterFunction::new_async(move |payload: Value| {
            let (ctx, handler) = (ctx.clone(), handler.clone());
            async move {
                only_identity(&Caller::asking(&ctx).await)?;
                Ok::<Answer, Error>(handler(parse_request(payload)?).await?)
            }
        })
        .description(description)
        .request_format(schema(schema_of::<Request>()))
        .response_format(schema(schema_of::<Answer>()))
        // They carry tokens.
        .observable(false)
        .metadata(json!({ "internal": true, "trace_hidden": true })),
    );
}

pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    let provider = Arc::new(Provider::new(ctx.clone()));
    let of = provider.clone();
    let whose = provider.clone();
    add(
        iii,
        ctx,
        TOKEN_ID,
        "Internal, for the identity worker: a token that says who the person signed in to iii cloud on this machine is, for the computer at audience and nobody else, as {token, expires_at}. SIGN_IN_REQUIRED: nobody is signed in with a session. NOT_A_MEMBER: this account can open no computer there.",
        move |request: TokenRequest| {
            let provider = of.clone();
            async move { provider.token(request).await }
        },
    );
    add(
        iii,
        ctx,
        SERVERS_ID,
        "Internal, for the identity worker: the computers that run now and that the person signed in to iii cloud on this machine may open, as {servers: [{url, name}]}. SIGN_IN_REQUIRED: nobody is signed in with a session.",
        move |_: ServersRequest| {
            let provider = whose.clone();
            async move { provider.servers().await }
        },
    );
    add(
        iii,
        ctx,
        VERIFY_ID,
        "Internal, for the identity worker on a team's server: whose token this is, when iii cloud made it for audience and it did not run out. It reads the keys iii cloud publishes and needs no sign-in here. NOT_A_MEMBER: it is not such a token.",
        move |request: VerifyRequest| {
            let provider = provider.clone();
            async move { provider.verify(request).await }
        },
    );
}
