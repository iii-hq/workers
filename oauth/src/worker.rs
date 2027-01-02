//! What the worker does, apart from the engine: [`crate::functions`] finds out who calls and hands it on.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use oauth2::RedirectUrl;

use crate::bound::Bound;
use crate::callers::forbidden;
use crate::config::{Grant, Live, Settings, Token};
use crate::error::{OauthError, Res, Trouble, codes};
use crate::pages::{self, CALLBACK_PATH, Ending, HttpReply, START_PATH};
use crate::provider::{ProviderClient, hand_off};
use crate::secret::Secret;
use crate::sign_in::{Handshake, SignInState, SignIns, Standing};
use crate::store::{Access, IdTokens, Vault};
use crate::tokens::{Changed, Tokens, unix_now};

pub struct Worker {
    pub live: Arc<Live>,
    pub tokens: Arc<Tokens>,
    provider: Arc<ProviderClient>,
    sign_ins: SignIns,
}

/// A sign-in to open in a browser. No `Debug`: whoever has the address can sign in with an account of theirs.
pub struct Begun {
    pub id: String,
    pub url: String,
    pub expires_at: i64,
}

impl Worker {
    pub fn new(
        live: Arc<Live>,
        vault: Arc<dyn Vault>,
        provider: ProviderClient,
        changed: Changed,
    ) -> Arc<Self> {
        let provider = Arc::new(provider);
        Arc::new(Self {
            tokens: Tokens::new(live.clone(), vault, provider.clone(), changed),
            live,
            provider,
            sign_ins: SignIns::default(),
        })
    }

    /// The access token `name`, for the worker `reader`. `None`: the settings have no such token.
    pub async fn token_for(&self, reader: &str, name: &str) -> Res<Option<Access>> {
        self.hand_out(reader, name, |tokens, token| async move {
            tokens.get(&token).await
        })
        .await
    }

    /// The ID tokens of `name`'s sign-in, for the worker `reader`.
    pub async fn id_token_for(&self, reader: &str, name: &str) -> Res<IdTokens> {
        self.hand_out(reader, name, |tokens, token| async move {
            if !token.has_identity() {
                return Err(no_identity());
            }
            tokens.get_id(&token).await
        })
        .await?
        .ok_or_else(OauthError::unknown_token)
    }

    /// What `ask` gets for the token `name`, if `reader` may have it. `None`: the settings have no such token.
    async fn hand_out<T, Fut>(
        &self,
        reader: &str,
        name: &str,
        ask: impl Fn(Arc<Tokens>, Arc<Token>) -> Fut,
    ) -> Res<Option<T>>
    where
        Fut: Future<Output = Res<T>>,
    {
        let allowed = |settings: &Settings| match settings.token(name) {
            Some(token) if token.readers.iter().any(|own| own == reader) => Ok(Some(token.clone())),
            Some(_) => {
                tracing::warn!(
                    worker = reader,
                    token = name,
                    "not one of this token's readers"
                );
                Err(forbidden())
            }
            None => Ok(None),
        };
        // Again when the settings changed while the provider was asked: its answer is for the old ones.
        for _ in 0..2 {
            let Some(token) = allowed(&self.live.get())? else {
                // Whoever gets `None` goes on with a key of its own, so it has to be true.
                return match self.live.problem() {
                    Some(_) => Err(OauthError::settings_broken()),
                    None => Ok(None),
                };
            };
            let got = ask(self.tokens.clone(), token.clone()).await?;
            if allowed(&self.live.get())?.is_some_and(|now| now.key == token.key) {
                return Ok(Some(got));
            }
        }
        Err(Trouble::SettingsChanged.into())
    }

    /// Starts a sign-in for the token `name`, and ends one that was under way for it. `front` is where a browser
    /// reaches iii's http worker.
    pub async fn start(&self, name: &str, front: &str) -> Res<Begun> {
        let settings = self.live.get();
        let token = settings.token(name).ok_or_else(OauthError::unknown_token)?;
        self.begin(token, front, None).await
    }

    /// The same for a worker that may have the token `name`, with a key of its own that the ID token has to carry
    /// ([`crate::bound`]).
    pub async fn start_bound(
        &self,
        reader: &str,
        name: &str,
        bind_key: &str,
        front: &str,
    ) -> Res<Begun> {
        let settings = self.live.get();
        let token = settings.token(name).ok_or_else(OauthError::unknown_token)?;
        if !token.readers.iter().any(|own| own == reader) {
            return Err(forbidden());
        }
        if !token.has_identity() {
            return Err(no_identity());
        }
        let bound = Bound::new(reader, bind_key)?;
        self.begin(token, front, Some(bound)).await
    }

    /// How a sign-in stands that `reader` started with [`Self::start_bound`].
    pub fn standing_for(&self, reader: &str, id: &str) -> Res<Standing> {
        self.sign_ins
            .standing_for(Instant::now(), id, reader)
            .ok_or_else(unknown_sign_in)
    }

    async fn begin(&self, token: &Arc<Token>, front: &str, bound: Option<Bound>) -> Res<Begun> {
        if token.provider.grant == Grant::ClientCredentials {
            return Err(OauthError::invalid(
                "nobody signs in for this token: its provider has grant `client_credentials`",
            ));
        }
        let endpoints = self.provider.endpoints(&token.provider).await?;
        if endpoints.no_pkce {
            return Err(Trouble::NoPkce.into());
        }
        if bound.is_some() && endpoints.issuer.is_none() {
            return Err(OauthError::invalid(
                "this provider has no `issuer` in oauth's settings, so its ID token can't be told from another's",
            ));
        }
        // Better now than after the person has been at the provider.
        self.tokens.app_secret(&token.provider).await?;
        let redirect = RedirectUrl::new(format!("{front}{CALLBACK_PATH}/{}", token.provider.name))
            .map_err(|_| OauthError::internal())?;
        let nonce = bound.as_ref().map(|bound| bound.nonce.as_str());
        let handoff = hand_off(token, &endpoints, &redirect, nonce).ok_or(Trouble::Unreadable)?;
        let started = self.sign_ins.begin(
            Instant::now(),
            handoff.url,
            Handshake {
                token: token.clone(),
                endpoints,
                redirect,
                state: handoff.state,
                verifier: handoff.verifier,
                bound,
            },
        );
        Ok(Begun {
            id: started.id,
            url: format!("{front}{START_PATH}/{}", started.link.expose()),
            expires_at: started.expires_at,
        })
    }

    pub fn standing(&self, id: &str) -> Res<Standing> {
        self.sign_ins
            .standing(Instant::now(), id)
            .ok_or_else(unknown_sign_in)
    }

    pub fn cancel(&self, id: &str) -> Res<Standing> {
        self.sign_ins
            .cancel(Instant::now(), id)
            .ok_or_else(unknown_sign_in)
    }

    /// Whether the provider ended it too.
    pub async fn remove(&self, name: &str) -> Res<bool> {
        // One that is being saved has the token's turn until it is written, and is removed after that.
        self.sign_ins.cancel_for(name);
        match self.tokens.remove(name).await? {
            Some(revoked) => Ok(revoked),
            None if self.live.get().token(name).is_some() => Ok(false),
            None => Err(OauthError::unknown_token()),
        }
    }

    /// The link a sign-in begins with.
    pub fn open(&self, link: &str) -> HttpReply {
        match self.sign_ins.open(Instant::now(), link) {
            Some(opened) => pages::go_on(&self.public_url(), &opened),
            None => pages::ending(Ending::Unknown),
        }
    }

    /// Empty: on this machine, over http.
    fn public_url(&self) -> String {
        self.live.get().public_url.clone().unwrap_or_default()
    }

    /// The way back from the provider.
    pub async fn come_back(
        self: &Arc<Self>,
        provider: &str,
        mut query: HashMap<String, String>,
        cookies: &Secret,
    ) -> HttpReply {
        let taken = query.remove("state").and_then(|state| {
            self.sign_ins
                .come_back(Instant::now(), provider, &state, |name| {
                    pages::cookie_in(cookies, name)
                })
        });
        let Some((id, handshake)) = taken else {
            return pages::ending(Ending::Unknown);
        };
        let (worker, sign_in) = (self.clone(), id.clone());
        // A task of its own: the code counts once, also when the browser has gone.
        let work = tokio::spawn(async move {
            let result = worker.finish(&sign_in, handshake, query).await;
            let (ending, state, missing, trouble) = match result {
                Ok(missing) if missing.is_empty() => {
                    (Ending::Done, SignInState::Done, missing, None)
                }
                Ok(missing) => (Ending::DoneWithLess, SignInState::Done, missing, None),
                Err(End::Declined) => (Ending::Declined, SignInState::Declined, vec![], None),
                Err(End::Stopped) => (Ending::Stopped, SignInState::Cancelled, vec![], None),
                Err(End::Failed(trouble)) => {
                    tracing::warn!(reason = trouble.reason(), "a sign-in failed");
                    (Ending::Failed, SignInState::Failed, vec![], Some(trouble))
                }
            };
            worker.sign_ins.finish(&sign_in, state, missing, trouble);
            ending
        });
        let ending = work.await.unwrap_or(Ending::Failed);
        pages::ending_of(&self.public_url(), provider, &id, ending)
    }

    /// Checks what the provider sent back, trades the code, and saves the tokens. The rights that are missing.
    async fn finish(
        &self,
        id: &str,
        handshake: Handshake,
        query: HashMap<String, String>,
    ) -> Result<Vec<String>, End> {
        let said = |name: &str| query.get(name).map(String::as_str);
        if !handshake.endpoints.came_from(said("iss")) {
            return Err(End::Failed(Trouble::WrongIssuer));
        }
        let code = match (said("code"), said("error")) {
            (Some(code), None) if !code.is_empty() => code,
            (None, Some("access_denied")) => return Err(End::Declined),
            _ => return Err(End::Failed(Trouble::Refused)),
        };
        let token = &handshake.token;
        self.unchanged(token)?;
        let app_secret = self.tokens.app_secret(&token.provider).await?;
        let answer = self
            .provider
            .exchange(
                &token.provider,
                &handshake.endpoints,
                app_secret.as_ref(),
                code,
                &handshake.verifier,
                &handshake.redirect,
            )
            .await
            .map_err(|trouble| match trouble {
                // `invalid_grant`: here it is the code that counts for nothing.
                Trouble::NeedsSignIn => Trouble::Refused,
                trouble => trouble,
            })?;
        let answered_at = unix_now();
        self.unchanged(token)?;
        // Before anything is kept.
        if let Some(bound) = &handshake.bound {
            bound.check(
                answer.id_token.as_ref(),
                handshake.endpoints.issuer.as_deref().unwrap_or_default(),
                &token.provider.client_id,
            )?;
        }
        let is_bound = handshake.bound.is_some();
        let commit = || -> Result<bool, Trouble> {
            self.unchanged(token)?;
            Ok(self.sign_ins.commit(id))
        };
        let replaced = self
            .tokens
            .replace(token, answer, answered_at, is_bound, commit)
            .await?;
        replaced.ok_or(End::Stopped)
    }

    /// The settings still have this token, for the same addresses and client id.
    fn unchanged(&self, token: &Token) -> Result<(), Trouble> {
        match self.live.get().token(&token.name) {
            Some(now) if now.provider.binding == token.provider.binding => Ok(()),
            _ => Err(Trouble::SettingsChanged),
        }
    }
}

/// Why a sign-in brought nothing.
enum End {
    Declined,
    Stopped,
    Failed(Trouble),
}

impl From<Trouble> for End {
    fn from(trouble: Trouble) -> Self {
        Self::Failed(trouble)
    }
}

fn no_identity() -> OauthError {
    OauthError::invalid(
        "this token has no ID token: its provider needs a person to sign in, and its `scopes` need `openid`",
    )
}

fn unknown_sign_in() -> OauthError {
    OauthError::new(
        codes::UNKNOWN_SIGN_IN,
        "no sign-in of this id: it ended some time ago, or oauth was started again",
    )
}
