//! Whose answers these are: the token gh runs with, which `gh auth login` and
//! `gh auth switch` change without a word to the worker. And the host it is for.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::time::Instant;

use super::facts::host_of;
use super::gh::{args, classify, failure, graphql, push_host, run};
use super::kept::{Got, Kept};
use crate::config::Config;
use crate::token::{self, Token};

/// How long the token of a login stands before gh is asked again: a video
/// comes in a hundred parts, and each asks whose it is.
const KNOWN_FOR: Duration = Duration::from_secs(3);
/// Whose a token is does not change; their name on GitHub can.
const NAMED_FOR: Duration = Duration::from_secs(600);
/// Logins and hosts remembered at once.
const MANY: usize = 16;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Account {
    /// What tells it from another, never the token itself. The same for
    /// everybody who is signed out.
    pub key: String,
    pub token: Option<String>,
}

type Known<T> = LazyLock<tokio::sync::Mutex<HashMap<String, (T, Instant)>>>;
static ACCOUNTS: Known<Account> = LazyLock::new(tokio::sync::Mutex::default);
static LOGINS: Known<String> = LazyLock::new(tokio::sync::Mutex::default);
static HOSTS: Known<String> = LazyLock::new(tokio::sync::Mutex::default);

fn remember<T>(known: &mut HashMap<String, (T, Instant)>, key: String, value: T) {
    if known.len() >= MANY {
        known.clear();
    }
    known.insert(key, (value, Instant::now()));
}

fn digest(parts: &[&str]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hex::encode(&hash.finalize()[..16])
}

/// The account gh answers for on `host` (its own default without one).
pub(crate) async fn account(cfg: &Config, host: Option<&str>) -> Result<Account, Error> {
    find(cfg, host, false).await
}

async fn find(cfg: &Config, host: Option<&str>, now: bool) -> Result<Account, Error> {
    let configured = token::installed()
        .token(&cfg.token)
        .await
        .map_err(Error::from)?;
    let bin = cfg.gh_bin();
    let of = |token: &str| digest(&[&bin, host.unwrap_or_default(), token]);
    let value = match &configured {
        Token::Value(value) => value.as_str(),
        Token::Ambient => "",
    };
    // On another host gh may pass this token over for the login it has there.
    if host.is_none_or(|h| h == "github.com") && !value.is_empty() {
        return Ok(Account {
            key: of(value),
            token: Some(value.to_string()),
        });
    }
    let question = digest(&["asked", &of(value)]);
    let mut known = ACCOUNTS.lock().await;
    if let Some((account, at)) = known.get(&question)
        && !now
        && at.elapsed() < KNOWN_FOR
    {
        return Ok(account.clone());
    }
    let mut args = args(["auth", "token"]);
    push_host(&mut args, host);
    let out = run(cfg, &args, None).await?;
    let token = out.stdout.trim();
    let token = (out.exit_code == Some(0) && !token.is_empty()).then(|| token.to_string());
    let account = Account {
        key: of(token.as_deref().unwrap_or_default()),
        token,
    };
    remember(&mut known, question, account.clone());
    Ok(account)
}

/// Their login; empty for somebody who is signed out.
pub(crate) async fn login(cfg: &Config, account: &Account) -> Result<String, Error> {
    if account.token.is_none() {
        return Ok(String::new());
    }
    let mut known = LOGINS.lock().await;
    if let Some((login, at)) = known.get(&account.key)
        && at.elapsed() < NAMED_FOR
    {
        return Ok(login.clone());
    }
    let out = run(cfg, &args(["api", "user", "--jq", ".login"]), None).await?;
    if out.exit_code != Some(0) {
        return Err(classify(&out));
    }
    let login = out.stdout.trim().to_string();
    if find(cfg, Some("github.com"), true).await?.token != account.token {
        return Err(changed());
    }
    remember(&mut known, account.key.clone(), login.clone());
    Ok(login)
}

pub(crate) const HOST_QUERY: &str = "query { viewer { url } }";

/// The host gh asks where a call names none.
pub(crate) async fn own_host(cfg: &Config) -> Result<String, Error> {
    let account = account(cfg, None).await?;
    let mut known = HOSTS.lock().await;
    if let Some((host, at)) = known.get(&account.key)
        && at.elapsed() < NAMED_FOR
    {
        return Ok(host.clone());
    }
    let answer = graphql(cfg, None, HOST_QUERY, json!({})).await?;
    let host = host_of(&answer.data["viewer"]);
    // Another login's host must not be remembered for this one.
    if find(cfg, None, true).await?.key != account.key {
        return Err(changed());
    }
    remember(&mut known, account.key, host.clone());
    Ok(host)
}

const CHANGED: &str = "account_changed";
fn changed() -> Error {
    failure(
        CHANGED,
        "gh signed in as somebody else meanwhile; ask again",
    )
}

/// The answer to `of` that `kept` has for the account gh runs as now, or what
/// `read` gives. An answer is only kept for the account it was read with.
pub(crate) async fn answered<T, F, Fut>(
    kept: &Kept<T>,
    cfg: &Config,
    host: Option<&str>,
    of: &Value,
    fresh: bool,
    read: F,
) -> Result<Got<T>, Error>
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(T, Duration), Error>>,
{
    let mut account = account(cfg, host).await?;
    let mut tries = 0;
    loop {
        let question = format!("{}\n{of}", account.key);
        let got = kept
            .get(&question, fresh, || async {
                let answer = read().await;
                if find(cfg, host, true).await?.key == account.key {
                    answer
                } else {
                    Err(changed())
                }
            })
            .await;
        match got {
            Err(Error::Remote { ref code, .. }) if code == CHANGED && tries == 0 => {
                tries += 1;
                account = find(cfg, host, false).await?;
            }
            got => return got,
        }
    }
}
