//! The functions on the engine: who may call each, and the two pages iii's http worker serves.
//!
//! Payloads are read here and not by the SDK, whose errors quote them.
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use iii_sdk::errors::Error;
use iii_sdk::{CallAction, CallRequest, IIIClient, RegisterFunction, Source};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::api::{
    ChangedEvent, EmptyRequest, GetTokenRequest, IdTokenAnswer, ListResponse, LoginRequest,
    PageRequest, RemoveResponse, SignInForRequest, SignInStatus, StartResponse, TokenAnswer,
    TokenKind, TokenRequest, TokenRow, TokenState, ids,
};
use crate::callers::{Call, Callers};
use crate::config::{Grant, HandsOut, Token};
use crate::error::{OauthError, Res, Trouble};
use crate::pages::{CALLBACK_PATH, HttpReply, START_PATH};
use crate::secret::Secret;
use crate::sign_in::Standing;
use crate::tokens::{Look, unix_now};
use crate::worker::{Begun, Worker};

pub struct Ctx {
    pub worker: Arc<Worker>,
    pub callers: Callers,
    /// The observers through which the http worker calls the two pages.
    routes: OnceLock<[String; 2]>,
}

impl Ctx {
    pub fn new(worker: Arc<Worker>, callers: Callers) -> Arc<Self> {
        Arc::new(Self {
            worker,
            callers,
            routes: OnceLock::new(),
        })
    }

    /// Where a browser reaches iii's http worker.
    async fn front(&self) -> Res<String> {
        let public_url = self.worker.live.get().public_url.clone();
        match public_url {
            Some(url) => Ok(url),
            None => self.callers.http_here().await,
        }
    }

    /// A page is for a browser: only what the http worker calls through this worker's own routes counts.
    fn only_a_browser(&self) -> Res<()> {
        let observer = Call::now().observer;
        match (self.routes.get(), observer) {
            (Some(routes), Some(observer)) if routes.contains(&observer) => Ok(()),
            _ => Err(OauthError::invalid("open this address in a browser")),
        }
    }
}

struct About {
    id: &'static str,
    /// `None`: the engine's own business, and hidden.
    title: Option<&'static str>,
    description: &'static str,
}

/// Registers every function it was started for. The routes come after, with [`serve_pages`].
pub fn register(iii: &IIIClient, ctx: &Arc<Ctx>) {
    if ctx.worker.live.hands_out() == HandsOut::All {
        register_get_token(iii, ctx);
    }
    register_the_others(iii, ctx);
}

fn register_get_token(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register_fn::<GetTokenRequest, Option<TokenAnswer>, _, _>(
        iii,
        ctx,
        About {
            id: ids::GET_TOKEN,
            title: Some("Get an access token"),
            description: "A fresh access token for the calling worker, renewed when it ends within two minutes: {type: \"oauth\", access_token, expires_at}, expires_at in Unix seconds. `provider` is the token's name in oauth's settings; null when the settings have no such token. Only the workers that token's `readers` name get it (TOKEN_FORBIDDEN otherwise), never an agent. NEEDS_SIGN_IN: a person has to sign in. PROVIDER_UNREACHABLE: try again later.",
        },
        get_token,
    );
}

fn register_the_others(iii: &IIIClient, ctx: &Arc<Ctx>) {
    register_fn::<GetTokenRequest, IdTokenAnswer, _, _>(
        iii,
        ctx,
        About {
            id: ids::GET_ID_TOKEN,
            title: Some("Get an ID token"),
            description: "The provider's ID token for the person who is signed in: {id_token, expires_at, first_id_token}, expires_at the end of id_token in Unix seconds. id_token is the newest and shows that this person is still there. first_id_token is the one of the sign-in with auth::sign_in_for and carries that key in its nonce, also after its own end; without such a sign-in there is none. An ID token alone proves nothing about who sends it: ask for the key. Whoever takes both checks both signatures, and that iss, sub and aud are the same in both; the end counts for the newest only. `provider` is the token's name in oauth's settings, with `openid` among its scopes. oauth doesn't check the signature: check it, the issuer, the client id and the end. Only the workers that token's `readers` name get it (TOKEN_FORBIDDEN otherwise), never an agent. NEEDS_SIGN_IN: a person has to sign in, also when the provider renews no ID token.",
        },
        get_id_token,
    );
    register_fn::<SignInForRequest, StartResponse, _, _>(
        iii,
        ctx,
        About {
            id: ids::SIGN_IN_FOR,
            title: Some("Start a sign-in with a key"),
            description: "Start a sign-in whose ID token carries a public key of the calling worker: {login_id, url, expires_at}. The person opens the url, sees the provider and which worker asks, and signs in. auth::sign_in_result says when, and then auth::get_id_token has the token. Its nonce is base64url(SHA-256(\"iii-oauth-key-v1\\n\" + bind_key)) without padding. The sign-in fails, and the stored one stays, when the provider doesn't return the nonce. It takes the place of the stored sign-in with its key, and ends one under way for this token or by this worker. Only for the workers that token's `readers` name, never an agent.",
        },
        sign_in_for,
    );
    register_fn::<LoginRequest, SignInStatus, _, _>(
        iii,
        ctx,
        About {
            id: ids::SIGN_IN_RESULT,
            title: Some("See how a sign-in with a key stands"),
            description: "How a sign-in of auth::sign_in_for stands, for the worker that started it: waiting, finishing, done, declined, cancelled, replaced, expired or failed (with the reason; not_bound: the provider doesn't return the nonce). No token is in it. Forgotten ten minutes after the sign-in's time is up.",
        },
        sign_in_result,
    );
    register_fn::<EmptyRequest, ListResponse, _, _>(
        iii,
        ctx,
        About {
            id: ids::LIST,
            title: Some("List the tokens"),
            description: "Every token of oauth's settings: its provider, how it stands (works, not_checked, needs_sign_in, unreachable, blocked), when the provider last gave one, its end, its rights and the workers that may read it. Never a value. For a page of iii and the terminal.",
        },
        list,
    );
    register_fn::<TokenRequest, RemoveResponse, _, _>(
        iii,
        ctx,
        About {
            id: ids::REMOVE,
            title: Some("Sign out and delete a token"),
            description: "End a token at its provider where that is possible, and delete it. Also for one that is no longer in the settings. For a page of iii and the terminal.",
        },
        remove,
    );
    register_fn::<TokenRequest, StartResponse, _, _>(
        iii,
        ctx,
        About {
            id: ids::START,
            title: Some("Start a sign-in"),
            description: "Start a sign-in for a token and return the address to open in a browser. It works once, for ten minutes, and ends an earlier one for the same token. The stored token stays until the new one is complete. For a page of iii and the terminal.",
        },
        start,
    );
    register_fn::<LoginRequest, SignInStatus, _, _>(
        iii,
        ctx,
        About {
            id: ids::STATUS,
            title: Some("See how a sign-in stands"),
            description: "How a sign-in stands: waiting, finishing, done (with the rights that are missing), declined, cancelled, replaced, expired or failed (with the reason). For a page of iii and the terminal.",
        },
        status,
    );
    register_fn::<LoginRequest, SignInStatus, _, _>(
        iii,
        ctx,
        About {
            id: ids::CANCEL,
            title: Some("Cancel a sign-in"),
            description: "Cancel a sign-in that is not over yet; the stored token stays as it was. Answers how it stands. For a page of iii and the terminal.",
        },
        cancel,
    );
    register_fn::<PageRequest, HttpReply, _, _>(
        iii,
        ctx,
        About {
            id: ids::START_PAGE,
            title: None,
            description: "Internal: the page a sign-in's address opens. Called by the http worker only.",
        },
        start_page,
    );
    register_fn::<PageRequest, HttpReply, _, _>(
        iii,
        ctx,
        About {
            id: ids::CALLBACK_PAGE,
            title: None,
            description: "Internal: the page a provider sends the browser back to. Called by the http worker only.",
        },
        callback_page,
    );
    iii.register_function(
        ids::ON_CHANGED,
        RegisterFunction::new(|event: ChangedEvent| Ok::<_, Error>(event))
            .description("Called after somebody signed in, a sign-in ended, or a token was removed, with the token's name; not after a renewal. Observe it, with a filter on input.token, to read that token again. Only the oauth worker calls it.")
            .metadata(json!({ "title": "A token changed" }))
            .private(),
    );
}

fn register_fn<Req, Resp, F, Fut>(iii: &IIIClient, ctx: &Arc<Ctx>, about: About, handler: F)
where
    Req: DeserializeOwned + JsonSchema + Send + 'static,
    Resp: Serialize + JsonSchema + Send + 'static,
    F: Fn(Arc<Ctx>, Req) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Res<Resp>> + Send + 'static,
{
    let About {
        id,
        title,
        description,
    } = about;
    let shared = ctx.clone();
    let handler = Arc::new(handler);
    let registration = RegisterFunction::new_async(move |payload: Value| {
        let (ctx, handler) = (shared.clone(), handler.clone());
        async move {
            let request = read_request::<Req>(payload)?;
            match handler(ctx, request).await {
                Ok(response) => Ok::<Resp, Error>(response),
                Err(error) => {
                    tracing::info!(function = id, code = error.code, "a call was refused");
                    Err(error.into())
                }
            }
        }
    })
    .description(description)
    .request_format(schema::<Req>())
    .response_format(schema::<Resp>())
    .metadata(match title {
        Some(title) => json!({ "title": title }),
        None => json!({ "internal": true }),
    })
    // An observer gets a copy of the input and the output: a token, a link or a code.
    .observable(false);
    iii.register_function(id, registration);
}

fn schema<T: JsonSchema>() -> Value {
    serde_json::to_value(schemars::schema_for!(T)).expect("a schema serializes")
}

/// Never quotes the payload: only a missing field is named.
fn read_request<T: DeserializeOwned>(payload: Value) -> Res<T> {
    let payload = match payload {
        Value::Null => json!({}),
        payload @ Value::Object(_) => payload,
        _ => return Err(OauthError::invalid("a request is an object")),
    };
    serde_json::from_value(payload).map_err(|error| {
        let text = error.to_string();
        let missing = text
            .strip_prefix("missing field `")
            .and_then(|rest| rest.split('`').next());
        OauthError::invalid(match missing {
            Some(field) => format!("missing field `{field}`"),
            None => "the request does not match the function's schema".to_owned(),
        })
    })
}

/// Serves the two pages on iii's http worker, for as long as this worker is connected.
pub fn serve_pages(iii: &IIIClient, ctx: &Arc<Ctx>) {
    let route = |path: String, target: &str| {
        let route =
            Source::function("http::on-request").args(json!({ "method": "GET", "path": path }));
        iii.observe(route, target)
    };
    let pages = [
        route(format!("{START_PATH}/:link"), ids::START_PAGE),
        route(format!("{CALLBACK_PATH}/:provider"), ids::CALLBACK_PAGE),
    ];
    let _ = ctx
        .routes
        .set([pages[0].id().to_owned(), pages[1].id().to_owned()]);
    tokio::spawn(async move {
        for page in pages {
            let ready = tokio::time::timeout(Duration::from_secs(30), page.ready()).await;
            if !matches!(ready, Ok(Ok(()))) {
                tracing::warn!(
                    "the http worker has not taken the sign-in pages, so nobody can sign in yet"
                );
                return;
            }
        }
    });
}

/// Calls `oauth::on-changed`, when anything observes it.
pub fn tell_changed(iii: &Arc<IIIClient>, token: &str) {
    if !iii.is_observed(ids::ON_CHANGED) {
        return;
    }
    let iii = iii.clone();
    let payload = json!({ "token": token });
    tokio::spawn(async move {
        let request = CallRequest {
            action: Some(CallAction::Void),
            ..CallRequest::new(ids::ON_CHANGED, payload)
        };
        if let Err(error) = iii.call(request).await {
            tracing::warn!(%error, "oauth::on-changed could not be called");
        }
    });
}

async fn get_token(ctx: Arc<Ctx>, request: GetTokenRequest) -> Res<Option<TokenAnswer>> {
    let reader = ctx.callers.reader(&Call::now()).await?;
    let access = ctx.worker.token_for(&reader, &request.provider).await?;
    Ok(access.map(|access| TokenAnswer {
        kind: TokenKind::Oauth,
        access_token: access.token,
        expires_at: access.expires_at,
    }))
}

async fn get_id_token(ctx: Arc<Ctx>, request: GetTokenRequest) -> Res<IdTokenAnswer> {
    let reader = ctx.callers.reader(&Call::now()).await?;
    let own = ctx.worker.id_token_for(&reader, &request.provider).await?;
    Ok(IdTokenAnswer {
        id_token: own.newest.token,
        expires_at: own.newest.expires_at,
        first_id_token: own.first,
    })
}

async fn sign_in_for(ctx: Arc<Ctx>, request: SignInForRequest) -> Res<StartResponse> {
    let reader = ctx.callers.reader(&Call::now()).await?;
    let front = ctx.front().await?;
    let SignInForRequest { provider, bind_key } = request;
    let begun = ctx
        .worker
        .start_bound(&reader, &provider, &bind_key, &front)
        .await?;
    tracing::info!(token = ?provider, who = ?reader, "a sign-in was started");
    Ok(begun.into())
}

async fn sign_in_result(ctx: Arc<Ctx>, request: LoginRequest) -> Res<SignInStatus> {
    let reader = ctx.callers.reader(&Call::now()).await?;
    let standing = ctx.worker.standing_for(&reader, &request.login_id)?;
    Ok(told(standing))
}

async fn list(ctx: Arc<Ctx>, _: EmptyRequest) -> Res<ListResponse> {
    ctx.callers.person(&Call::now()).await?;
    let settings = ctx.worker.live.get();
    let mut tokens = Vec::new();
    for token in settings.tokens() {
        let look = ctx.worker.tokens.look(token).await;
        tokens.push(row(token, look, unix_now()));
    }
    Ok(ListResponse {
        tokens,
        settings_problem: ctx.worker.live.problem(),
    })
}

/// How a token stands, in the words of the list.
pub fn row(token: &Token, look: Look, now: i64) -> TokenRow {
    let person = token.provider.grant == Grant::AuthorizationCode;
    let held = look.held.as_ref();
    let cannot_be_renewed = person
        && held.is_some_and(|held| held.refresh_token.is_none() && held.expires_at.is_some());
    let state = match (look.trouble, held) {
        (Some(Trouble::NeedsSignIn), _) => TokenState::NeedsSignIn,
        (Some(Trouble::Unreachable), _) => TokenState::Unreachable,
        (Some(_), _) => TokenState::Blocked,
        (None, Some(held)) if cannot_be_renewed && !held.is_alive(now) => TokenState::NeedsSignIn,
        (None, Some(_)) => TokenState::Works,
        (None, None) => TokenState::NotChecked,
    };
    let reason = match look.trouble {
        Some(trouble) if state == TokenState::Blocked => Some(trouble.reason().to_owned()),
        None if cannot_be_renewed => Some("cannot_be_renewed".to_owned()),
        _ => None,
    };
    TokenRow {
        name: token.name.clone(),
        provider: token.provider.name.clone(),
        state,
        reason,
        worked_at: held.map(|held| held.worked_at),
        expires_at: held.and_then(|held| held.expires_at),
        rights: held.map(|held| held.rights.clone()),
        missing: held.map_or_else(Vec::new, |held| held.missing(&token.scopes)),
        readers: token.readers.clone(),
    }
}

async fn remove(ctx: Arc<Ctx>, request: TokenRequest) -> Res<RemoveResponse> {
    let who = ctx.callers.person(&Call::now()).await?;
    let ended_at_provider = ctx.worker.remove(&request.token).await?;
    tracing::info!(token = ?request.token, ?who, "a sign-in was removed");
    Ok(RemoveResponse {
        removed: true,
        ended_at_provider,
    })
}

async fn start(ctx: Arc<Ctx>, request: TokenRequest) -> Res<StartResponse> {
    let who = ctx.callers.person(&Call::now()).await?;
    let front = ctx.front().await?;
    let begun = ctx.worker.start(&request.token, &front).await?;
    tracing::info!(token = ?request.token, ?who, "a sign-in was started");
    Ok(begun.into())
}

impl From<Begun> for StartResponse {
    fn from(begun: Begun) -> Self {
        Self {
            login_id: begun.id,
            url: begun.url,
            expires_at: begun.expires_at,
        }
    }
}

async fn status(ctx: Arc<Ctx>, request: LoginRequest) -> Res<SignInStatus> {
    ctx.callers.person(&Call::now()).await?;
    ctx.worker.standing(&request.login_id).map(told)
}

async fn cancel(ctx: Arc<Ctx>, request: LoginRequest) -> Res<SignInStatus> {
    ctx.callers.person(&Call::now()).await?;
    ctx.worker.cancel(&request.login_id).map(told)
}

fn told(standing: Standing) -> SignInStatus {
    SignInStatus {
        login_id: standing.id,
        token: standing.token,
        state: standing.state,
        expires_at: standing.expires_at,
        missing: standing.missing,
        reason: standing.trouble.map(|trouble| trouble.reason().to_owned()),
        message: standing.trouble.map(|trouble| trouble.text().to_owned()),
    }
}

async fn start_page(ctx: Arc<Ctx>, request: PageRequest) -> Res<HttpReply> {
    ctx.only_a_browser()?;
    let link = request.path_params.get("link").map_or("", String::as_str);
    Ok(ctx.worker.open(link))
}

async fn callback_page(ctx: Arc<Ctx>, mut request: PageRequest) -> Res<HttpReply> {
    ctx.only_a_browser()?;
    let provider = request.path_params.remove("provider").unwrap_or_default();
    let cookies = request
        .headers
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("cookie"))
        .map_or_else(|| Secret::new(""), |(_, value)| Secret::new(value));
    Ok(ctx
        .worker
        .come_back(&provider, request.query_params, &cookies)
        .await)
}

#[cfg(test)]
mod tests;
