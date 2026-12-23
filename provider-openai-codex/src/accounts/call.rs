//! Which credential a call to OpenAI takes: its account's. Without accounts,
//! the provider's own session (`session.rs`).

use std::sync::{Arc, OnceLock};

use iii_harness_accounts::wire::Refusal;
use iii_harness_accounts::{Accounts, Place};
use serde_json::Value;

use super::file::{self, AuthFile, ChatGpt};
use super::person::Who;
use super::{Codex, locked, renew};
use crate::auth::Person;
use crate::session::{AuthManager, CredentialSource, ResolvedCredential, SessionError};

/// The account a stream asks for: `provider_options.account`, the one the
/// harness froze for the turn.
pub(crate) fn requested_account(options: Option<&Value>) -> Option<&str> {
    let account = options?.get("account")?.as_str()?.trim();
    (!account.is_empty()).then_some(account)
}

/// Where the provider's calls to OpenAI get their credential.
#[derive(Clone)]
pub struct CodexAuth {
    session: Arc<AuthManager>,
    /// `None`: the provider's own session alone.
    accounts: Option<Accounts<Codex>>,
}

impl From<Arc<AuthManager>> for CodexAuth {
    fn from(session: Arc<AuthManager>) -> Self {
        Self {
            session,
            accounts: None,
        }
    }
}

impl CodexAuth {
    pub fn new(session: Arc<AuthManager>, accounts: Accounts<Codex>) -> Self {
        Self {
            session,
            accounts: Some(accounts),
        }
    }

    pub fn session(&self) -> &Arc<AuthManager> {
        &self.session
    }

    pub fn accounts(&self) -> Option<&Accounts<Codex>> {
        self.accounts.as_ref()
    }

    /// The credential of one call, which stays on its account though the
    /// default moves meanwhile. Without an account it is the default one's.
    pub async fn on(&self, account: Option<&str>) -> Result<CallAuth, SessionError> {
        let Some(accounts) = &self.accounts else {
            return Ok(self.session.clone().into());
        };
        let place = place(accounts, account).await?;
        let call = OnAccount::new(accounts.clone(), place);
        // A removal that looked before this call was there has it off the list.
        let id = &call.place.account;
        match accounts.place(Some(id)).await {
            Err(refusal) if refusal.code == "unknown_account" => return Err(unknown_account(id)),
            _ => {}
        }
        Ok(CallAuth {
            session: self.session.clone(),
            account: Some(Arc::new(call)),
            began_as: Arc::default(),
        })
    }
}

/// Where the account `asked` for is, the default one for none. While the list
/// can't be read and nobody knows which one that is, a call runs on nobody.
async fn place(accounts: &Accounts<Codex>, asked: Option<&str>) -> Result<Place, SessionError> {
    let place = accounts.place(asked).await;
    place.map_err(|refusal| match refusal.code == "unknown_account" {
        true => unknown_account(asked.unwrap_or_default()),
        false => account_error(
            "accounts_unavailable",
            "The Codex accounts could not be read. Try again.".into(),
        ),
    })
}

fn unknown_account(id: &str) -> SessionError {
    account_error(
        "unknown_account",
        format!("There is no Codex account \"{id}\". Choose another account, then try again."),
    )
}

/// [`CodexAuth::on`]'s answer. While one is alive its account is in use.
#[derive(Clone)]
pub struct CallAuth {
    session: Arc<AuthManager>,
    account: Option<Arc<OnAccount>>,
    /// Whose the first credential of this call was.
    began_as: Arc<OnceLock<Person>>,
}

impl From<Arc<AuthManager>> for CallAuth {
    fn from(session: Arc<AuthManager>) -> Self {
        Self {
            session,
            account: None,
            began_as: Arc::default(),
        }
    }
}

impl CallAuth {
    /// The credential now. `rejected`: the token OpenAI just refused; what is
    /// answered then is another one. It is always the same person's: one
    /// ChatGPT account may be a whole workspace's.
    pub async fn resolve(
        &self,
        rejected: Option<&str>,
    ) -> Result<Option<ResolvedCredential>, SessionError> {
        let resolved = match &self.account {
            Some(account) => account.resolve(&self.session, rejected).await?,
            None => self.session.resolve(rejected).await?,
        };
        if let Some(resolved) = &resolved {
            let now = Person::of(&resolved.value);
            if !self.began_as.get_or_init(|| now.clone()).goes_on_as(&now) {
                return Err(SessionError::another_person());
            }
        }
        Ok(resolved)
    }

    /// Whether `fresh`, the answer after a refusal, is worth another call:
    /// the vault's credential is never renewed, nor the CLI's without
    /// accounts.
    pub fn renewed(&self, fresh: &ResolvedCredential) -> bool {
        match fresh.source {
            CredentialSource::Managed => true,
            CredentialSource::Local => self.account.is_some(),
            CredentialSource::Vault => false,
        }
    }
}

struct OnAccount {
    accounts: Accounts<Codex>,
    place: Place,
}

impl OnAccount {
    /// Before anything of the account is read: its removal waits for it.
    fn new(accounts: Accounts<Codex>, place: Place) -> Self {
        let mut running = locked(&accounts.harness().calls.running);
        *running.entry(place.account.clone()).or_default() += 1;
        drop(running);
        Self { accounts, place }
    }
}

impl Drop for OnAccount {
    fn drop(&mut self) {
        let mut running = locked(&self.accounts.harness().calls.running);
        if let Some(count) = running.get_mut(&self.place.account) {
            *count -= 1;
            if *count == 0 {
                running.remove(&self.place.account);
            }
        }
    }
}

impl OnAccount {
    async fn resolve(
        &self,
        session: &Arc<AuthManager>,
        rejected: Option<&str>,
    ) -> Result<Option<ResolvedCredential>, SessionError> {
        let mut renewed: Option<Result<(), Refusal>> = None;
        loop {
            let read = match self.place.builtin {
                true => match self.accounts.harness().who().await? {
                    Who::Cli(AuthFile::Nothing) => return Ok(None),
                    Who::Cli(read) => read,
                    Who::Provider(_) => {
                        let own = session.resolve(rejected).await?;
                        // The vault's went since, and it is the CLI's.
                        let cli = |own: &ResolvedCredential| own.source == CredentialSource::Local;
                        return match own.as_ref().is_some_and(cli) {
                            true => Err(SessionError::changed()),
                            false => Ok(own),
                        };
                    }
                },
                false => match &self.place.folder {
                    Some(home) => file::read(home).await,
                    None => AuthFile::Nothing,
                },
            };
            let chatgpt = self.chatgpt(read)?;
            let refused = self.refused(&chatgpt, rejected);
            if !refused && !chatgpt.expired() {
                if chatgpt.expires_within(renew::EARLY) {
                    let (accounts, place) = (self.accounts.clone(), self.place.clone());
                    renew::in_the_background(accounts, place, chatgpt.token());
                }
                return Ok(Some(ResolvedCredential {
                    value: chatgpt.credential,
                    source: CredentialSource::Local,
                }));
            }
            // It isn't over: Codex goes on, or something else has the account.
            if let Some(Err(refusal)) = &renewed
                && refusal.code == "busy"
            {
                return Err(account_error("busy", refusal.message.clone()));
            }
            if renewed.is_some() {
                let what = match refused {
                    true => "was refused by OpenAI",
                    false => "has expired, and Codex could not renew it",
                };
                let whose = self.whose();
                return Err(account_error(
                    "auth_expired",
                    format!("{whose} {what}. Sign in again, then try again."),
                ));
            }
            renewed = Some(renew::renew(&self.accounts, &self.place, chatgpt.token()).await);
        }
    }

    /// Whether OpenAI refused the token the account still has.
    fn refused(&self, chatgpt: &ChatGpt, rejected: Option<&str>) -> bool {
        let Some(token) = chatgpt.token() else {
            return false;
        };
        let calls = &self.accounts.harness().calls;
        if rejected == Some(&token) {
            let account = self.place.account.clone();
            locked(&calls.refused).insert(account, token.clone());
        }
        calls.refused(&self.place.account, &token)
    }

    fn whose(&self) -> String {
        match self.place.builtin {
            true => "Codex's sign-in on this computer".into(),
            false => format!(
                "The sign-in of the Codex account \"{}\"",
                self.place.account
            ),
        }
    }

    fn chatgpt(&self, read: AuthFile) -> Result<ChatGpt, SessionError> {
        let whose = self.whose();
        let (code, message) = match read {
            AuthFile::ChatGpt(chatgpt) => return Ok(chatgpt),
            AuthFile::Nothing => (
                "not_signed_in",
                format!(
                    "The Codex account \"{}\" is not signed in. Sign it in, then try again.",
                    self.place.account
                ),
            ),
            AuthFile::ApiKey => (
                "not_signed_in",
                format!(
                    "{whose} is an API key, and these models need a ChatGPT one. Sign in with \
                     ChatGPT, then try again."
                ),
            ),
            AuthFile::Keyring => (
                SessionError::KEYRING,
                format!(
                    "{whose} is in this computer's keyring, where no chat can read it. Set \
                     cli_auth_credentials_store = \"file\" in Codex's config.toml, then sign in \
                     again."
                ),
            ),
            AuthFile::Unreadable => (
                "accounts_unavailable",
                format!("{whose} could not be read. Try again."),
            ),
        };
        Err(account_error(code, message))
    }
}

fn account_error(code: &str, message: String) -> SessionError {
    SessionError {
        code: code.into(),
        message,
    }
}
