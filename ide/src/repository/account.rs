//! `shell::repository::clone-with-account`: a clone with the login another
//! worker has. That worker opens a relay for it, and only the name of the
//! account comes here.

use std::sync::Arc;
use std::time::Duration;

use iii_sdk::InvocationCtx;
use iii_sdk::errors::Error;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::address::Address;
use super::asker::only_the_person;
use super::clones::{Clones, How};
use super::failure::{Failure, Reason};
use super::follow::{Stopped, stopped};
use super::relay::{Calls, Open, Relay, Secret};
use super::status::{CloneRequest, CloneResponse};
use crate::config::ShellConfig;
use crate::fs::error::FsError;
use crate::worktree::list::refuse;

const OPEN: &str = "github::relay::open";
/// Its answer without a token.
const NO_OWN_LOGIN: &str = "no_own_login";
const GITHUB: &str = "github.com";
/// It asks GitHub first.
const OPENING: Duration = Duration::from_secs(30);

/// A worker that has a login of its own.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AccountWorker {
    /// The account in the `github` worker's settings, for repositories on
    /// github.com.
    Github,
}

// Not `Debug`: `url` can hold a login.
#[derive(Deserialize, JsonSchema)]
pub struct AccountCloneRequest {
    #[serde(flatten)]
    pub clone: CloneRequest,
    /// The worker whose account it is cloned with.
    pub account: AccountWorker,
    /// The number the repository has at its host, when it is known from
    /// before: another one that has its name by now is not cloned.
    #[serde(default)]
    pub repository_id: Option<u64>,
}

/// With whom something is cloned, and what GitHub said it is. Whoever fetches
/// later goes by this, and not by the folder's own settings, which anything
/// that works in the folder can change.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
pub struct Account {
    pub worker: AccountWorker,
    /// The name of the account, once it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
    /// The number the repository has at its host, which stays when it gets
    /// another name. Every other try has to find the same one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository_id: Option<u64>,
    /// `owner/name` as the host gave it with that number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_name: Option<String>,
    /// The `https` address of that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
}

/// What `github::relay::open` answers, besides its `id`.
#[derive(Deserialize)]
struct Opened {
    port: u16,
    repository: Repository,
    login: String,
}

#[derive(Deserialize)]
struct Repository {
    id: u64,
    full_name: String,
}

impl Clones {
    /// The same clone, with an account, for the person alone.
    pub async fn start_with_account(
        &self,
        req: AccountCloneRequest,
        cfg: Arc<ShellConfig>,
        call: Option<&InvocationCtx>,
    ) -> Result<CloneResponse, FsError> {
        only_the_person(&*self.0.calls, call).await?;
        // Before anything is noted, or asked of another worker.
        if Address::parse(&req.clone.url)?
            .owner_and_name(GITHUB)
            .is_none()
        {
            return Err(refuse(
                "only a repository of github.com can be cloned with the github worker's account",
            ));
        }
        if req.clone.older_files_later {
            return Err(refuse(
                "with an account everything is fetched at once: later git would have to ask \
                 without it",
            ));
        }
        let account = Account {
            worker: req.account,
            login: None,
            repository_id: req.repository_id,
            full_name: None,
            address: None,
        };
        self.start_as(req.clone, cfg, None, Some(account)).await
    }

    /// Opens the relay for clone `id`, and notes with whom that is.
    pub(super) async fn way_in(
        &self,
        id: &str,
        address: &Address,
        account: Account,
        stop: &mut Stopped,
    ) -> Result<Relay, Failure> {
        let opening = open(self.0.calls.clone(), address.clone(), account);
        // On its own: a relay that opens after a stop is closed at once, as
        // nobody takes it.
        let opening = tokio::spawn(opening);
        let (relay, account) = tokio::select! {
            biased;
            why = stopped(stop) => return Err(why),
            opened = opening => opened.map_err(Failure::failed)??,
        };
        self.change(id, How::Kept, |entry| {
            entry.record.status.account = Some(account);
        })
        .map_err(Failure::failed)?;
        Ok(relay)
    }
}

async fn open(
    calls: Arc<dyn Calls>,
    address: Address,
    mut account: Account,
) -> Result<(Relay, Account), Failure> {
    let name = address.owner_and_name(GITHUB).ok_or_else(odd)?;
    let secret = Secret::new().ok_or_else(|| Failure::failed("this computer has no randomness"))?;
    let ask = json!({ "repository": name, "secret_sha256": secret.sha256() });
    let answer = match calls.call(OPEN, ask, OPENING).await {
        Ok(answer) => answer,
        Err(error) => return Err(why_not(&error)),
    };
    // Its number first: whatever else is wrong, it is to be closed.
    let id = answer["id"].as_str().ok_or_else(odd)?.to_string();
    let open = Open::new(id, calls);
    let opened: Opened = serde_json::from_value(answer).map_err(|_| odd())?;
    if account
        .repository_id
        .is_some_and(|id| id != opened.repository.id)
    {
        return Err(Failure::new(
            Reason::OtherRepository,
            "Another repository has this name now, so it was not cloned.",
        ));
    }
    let now = Address::parse(&format!("https://{GITHUB}/{}", opened.repository.full_name));
    let now = now.map_err(|_| odd())?;
    if !is_a_name(&opened.login)
        || now.owner_and_name(GITHUB).as_ref() != Some(&opened.repository.full_name)
    {
        return Err(odd());
    }
    if !secret.is_known_at(opened.port).await {
        return Err(Failure::failed(
            "the github worker runs on another computer, and its account can only be used on that \
             one",
        ));
    }
    let renamed_to = (!now.same_as(&address)).then(|| now.to_string());
    account.login = Some(opened.login.clone());
    account.repository_id = Some(opened.repository.id);
    account.full_name = Some(opened.repository.full_name);
    account.address = Some(now.to_string());
    let relay = Relay {
        through: secret.way_to(opened.port).ok_or_else(odd)?,
        renamed_to,
        login: opened.login,
        open,
    };
    Ok((relay, account))
}

fn is_a_name(login: &str) -> bool {
    let known = |b: u8| b.is_ascii_alphanumeric() || b"-_[]".contains(&b);
    (1..=100).contains(&login.len()) && login.bytes().all(known)
}

fn odd() -> Failure {
    Failure::failed("the github worker answered something this worker does not understand")
}

/// Its own words stay where they are: this worker knows what each code means.
fn why_not(error: &Error) -> Failure {
    let code = match error {
        Error::Remote { code, .. } => code.to_ascii_lowercase(),
        _ => String::new(),
    };
    match &*code {
        // gh uses the login of the computer then, and that is not the account
        // the person was asked about.
        NO_OWN_LOGIN => Failure::new(
            Reason::LoginRefused,
            "The github worker has no login of its own. Give it a token, or clone without an \
             account.",
        ),
        "not_found" => Failure::new(
            Reason::NotFound,
            "The repository was not found, or the github worker's account cannot see it.",
        ),
        "bad_token" => Failure::new(
            Reason::LoginRefused,
            "GitHub does not take the github worker's login any more. Sign in there again.",
        ),
        "forbidden" => Failure::new(
            Reason::LoginRefused,
            "GitHub does not let the github worker's account in: it may lack a right, or an \
             organization wants its login authorized first.",
        ),
        "offline" => Failure::new(Reason::NoNetwork, "GitHub could not be reached."),
        "rate_limited" => Failure::failed("GitHub asks to wait before the next try"),
        "function_not_found" => Failure::failed(
            "it needs the github worker, in a version that can open the way for git",
        ),
        "only_github_com" => {
            Failure::failed("the github worker is signed in to another server than github.com")
        }
        code if code.starts_with("token_") || code == "invalid_token_reference" => Failure::new(
            Reason::LoginRefused,
            "The login in the github worker's settings cannot be read.",
        ),
        _ => Failure::failed("the github worker did not open the way for git"),
    }
}

/// What a fetch through a relay ended with. Git speaks of the relay, and of
/// this computer's login, and both are not what a person knows.
pub fn in_its_words(failure: Failure, login: &str) -> Failure {
    let message = match failure.reason {
        Reason::NotFound => format!("GitHub did not let {login} read this repository."),
        Reason::NoNetwork => "The connection to GitHub broke off.".into(),
        _ => return failure,
    };
    Failure::new(failure.reason, message)
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
