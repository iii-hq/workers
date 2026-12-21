//! Who the built-in account is, `default` (D306): one person, whoever asks
//! for whatever, with its name or without one. Two may have signed in: one to
//! the CLI, in a terminal or through these accounts, and one to this provider
//! in the console. It is the one who signed in through iii last. While nobody
//! did through these accounts, it is as it was before there were any: who
//! signed in to the provider, then who signed in to the CLI.

use std::time::Duration;

use iii_harness_accounts::{Held, Identity};
use serde_json::Value;

use super::Codex;
use super::file::{self, AuthFile, ChatGpt};
use crate::auth::{self, Person};
use crate::session::{SessionError, Stored};

/// How long the vault may take to say who the provider's session is.
const SESSION_WAIT: Duration = Duration::from_secs(2);

/// Whose credential the built-in account runs on.
pub enum Who {
    /// Who signed in to the provider: nobody, once they signed out there.
    Provider(Stored),
    /// Who signed in to the CLI: what its file holds, also nothing.
    Cli(AuthFile),
}

impl Codex {
    pub(super) async fn who(&self) -> Result<Who, SessionError> {
        let cli = match &self.home {
            Some(home) => file::read(home).await,
            None => AuthFile::Nothing,
        };
        let nobody = matches!(cli, AuthFile::Nothing | AuthFile::ApiKey);
        let provider = self.session.stored().await?;
        let cli_last = self.notes.signed_in().await > provider.signed_in_ms();
        Ok(match provider {
            _ if cli_last && !nobody => Who::Cli(cli),
            Stored::Nothing => Who::Cli(cli),
            provider => Who::Provider(provider),
        })
    }

    /// [`Self::who`] for one who only asks: what isn't told soon isn't known.
    pub(super) async fn who_soon(&self) -> Option<Who> {
        let who = tokio::time::timeout(SESSION_WAIT, self.who()).await;
        who.ok()?.ok()
    }

    /// The person in the built-in account's own file, when the account runs as
    /// them: a turn of the CLI's is another's otherwise.
    pub(super) async fn who_in_file(&self) -> Option<ChatGpt> {
        let provider = match self.who_soon().await? {
            Who::Cli(AuthFile::ChatGpt(chatgpt)) => return Some(chatgpt),
            Who::Cli(_) => return None,
            Who::Provider(provider) => person(&provider)?,
        };
        match file::read(self.home.as_ref()?).await {
            AuthFile::ChatGpt(chatgpt) if chatgpt.person.is(&provider) => Some(chatgpt),
            _ => None,
        }
    }

    pub(super) fn providers_identity(&self, stored: &Stored) -> Identity {
        let (credential, refused) = match stored {
            Stored::Nothing => return Identity::signed_out(),
            Stored::Session(record) => {
                let Some(credential) = value(stored) else {
                    return Identity::signed_out();
                };
                (credential, record.needs_login)
            }
            Stored::Vault(credential) => {
                let token = crate::config::extract_access_token(credential);
                // One without a token is an API key: no chat runs on it.
                let refused = token.is_none_or(|token| self.session.refused(&token));
                (credential.clone(), refused)
            }
        };
        let person = person(stored).unwrap_or_default();
        let expires_at = auth::credential_expires_at(&credential);
        Identity {
            held: if refused { Held::Refused } else { Held::SignIn },
            token_expired: expires_at.is_some_and(|at| at <= crate::now_ms() / 1000),
            email: person.email,
            workspace: person.account,
            plan: person.plan,
            ..Identity::default()
        }
    }
}

fn value(stored: &Stored) -> Option<Value> {
    match stored {
        Stored::Session(record) => serde_json::to_value(record.credential.as_ref()?).ok(),
        Stored::Vault(credential) => Some(credential.clone()),
        Stored::Nothing => None,
    }
}

fn person(stored: &Stored) -> Option<Person> {
    let id_token = match stored {
        Stored::Session(record) => record.credential.as_ref()?.id_token.as_deref(),
        _ => None,
    };
    Some(Person::of(&value(stored)?, id_token))
}
