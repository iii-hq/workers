//! Who gh is signed in as on a host, and what that host is called. A call that
//! names no host goes to gh's own, which only its answer names.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use iii_sdk::errors::Error;
use serde_json::{Value, json};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::problems::{Asked, invalid};
use crate::config::Config;
use crate::reads::facts::{host_of, some};
use crate::reads::gh::{failure, graphql};
use crate::reads::kept::Order;
use crate::reads::who::{self, Account};

pub(crate) const ME_QUERY: &str = "query { viewer { login url } }";
/// Logins remembered at once.
const MANY: usize = 16;
/// A host that did not answer is not waited for again before this.
const SILENT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Me {
    /// Such as `github.com`.
    pub host: String,
    pub login: String,
    /// What tells the account from another, never its token.
    pub key: String,
    /// Answers from before may be to another name of theirs.
    pub since: Order,
}

impl Me {
    /// Refuses when `account` names somebody else.
    pub fn answers_for(&self, account: Option<&str>) -> Result<(), Error> {
        match account.filter(|account| *account != self.login) {
            Some(account) => Err(invalid(format!(
                "The worker is signed in to {} as {}, not as {account}.",
                self.host, self.login
            ))),
            None => Ok(()),
        }
    }
}

/// What is known of one account.
#[derive(Default)]
struct Known {
    me: Option<Arc<Me>>,
    /// Its host did not answer: the code and the words of that, and when.
    silent: Option<(String, String, Instant)>,
}

/// By account, which is another one on each host. Whoever asks about one waits
/// for that one alone.
type Accounts = HashMap<String, Arc<tokio::sync::Mutex<Known>>>;
static KNOWN: LazyLock<Mutex<Accounts>> = LazyLock::new(Mutex::default);

fn accounts() -> MutexGuard<'static, Accounts> {
    KNOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn account(key: &str) -> Arc<tokio::sync::Mutex<Known>> {
    let mut accounts = accounts();
    if accounts.len() >= MANY && !accounts.contains_key(key) {
        accounts.clear();
    }
    accounts.entry(key.to_string()).or_default().clone()
}

/// What each host of `allowed_hosts` says that it is called, once it was asked:
/// another name than the one it is listed by, when that is an alias.
static REPORTED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

fn reported() -> MutexGuard<'static, HashMap<String, String>> {
    REPORTED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// GitHub says another login than this: asks again who it is.
pub(super) fn forget(me: &Me) {
    accounts().remove(&me.key);
}

/// Whether an answer that GitHub gave to `login` is one of this account. One
/// that took another name has answers of before, with the old name.
pub(super) async fn owns(
    cfg: &Config,
    host: Option<&str>,
    me: &Me,
    login: &str,
    asked: Order,
) -> Result<bool, Error> {
    if login == me.login {
        return Ok(true);
    }
    Ok(asked < me.since && who::account(cfg, host).await?.key == me.key)
}

fn read(account: &Account, viewer: &Value, since: Order) -> Option<Me> {
    let host = Some(host_of(viewer)).filter(|host| !host.is_empty())?;
    Some(Me {
        host: host.to_ascii_lowercase(),
        login: some(&viewer["login"])?,
        key: account.key.clone(),
        since,
    })
}

/// Costs GitHub one point the first time; an account stays who it is, until
/// [`forget`].
pub(super) async fn me(cfg: &Config, host: Option<&str>) -> Result<Arc<Me>, Error> {
    if host.is_some_and(|host| host.contains(':')) {
        return Err(failure(
            "unsupported",
            "A host with a port cannot be read, only written to.",
        ));
    }
    let account = who::account(cfg, host).await?;
    if account.token.is_none() {
        return Err(failure("not_signed_in", "gh is not signed in"));
    }
    let known = self::account(&account.key);
    let mut known = known.lock().await;
    if let Some(me) = &known.me {
        return Ok(me.clone());
    }
    if let Some((code, message, at)) = &known.silent
        && at.elapsed() < SILENT
    {
        return Err(Error::Remote {
            code: code.clone(),
            message: message.clone(),
            stacktrace: None,
        });
    }
    let since = Order::next();
    let answer = graphql(cfg, host, ME_QUERY, json!({})).await;
    if let Err(Error::Remote { code, message, .. }) = &answer
        && matches!(code.as_str(), "offline" | "timeout")
    {
        known.silent = Some((code.clone(), message.clone(), Instant::now()));
    }
    let answer = answer?;
    let me = read(&account, &answer.data["viewer"], since)
        .ok_or_else(|| failure("github_error", "GitHub did not say who is signed in"))?;
    // Another login's host must not be remembered for this one.
    if who::account_now(cfg, host).await?.key != account.key {
        return Err(who::changed());
    }
    if let Some(host) = host {
        reported().insert(host.to_ascii_lowercase(), me.host.clone());
    }
    let me = Arc::new(me);
    known.me = Some(me.clone());
    Ok(me)
}

/// What gh's own host is called.
pub(crate) async fn own_host(cfg: &Config) -> Result<String, Error> {
    Ok(me(cfg, None).await?.host.clone())
}

/// One of the hosts this worker reads: gh's own, or one a person listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Host {
    /// As gh is told it: none for its own.
    pub told: Option<String>,
    /// What it says that it is called, when that is known.
    pub name: Option<String>,
}

/// What gh's own host is called, while it doesn't say so itself; and whether
/// that is certain.
pub(super) fn guess() -> (String, bool) {
    let named = std::env::var("GH_HOST").ok();
    let named = named.filter(|host| !host.is_empty());
    let certain = named.is_some();
    (named.unwrap_or_else(|| "github.com".into()), certain)
}

impl Host {
    /// gh's own, while nobody knows what it is called.
    pub fn unnamed() -> Self {
        Self {
            told: None,
            name: None,
        }
    }

    /// The `id` of its source. gh's own keeps it whatever it is called.
    pub fn source(&self) -> String {
        format!("github:{}", self.told.as_deref().unwrap_or("default"))
    }

    /// Who is signed in there. gh's own host is another one as soon as gh has
    /// another login, and what was meant for the one is not told to the other.
    pub async fn me(&self, cfg: &Config) -> Result<Arc<Me>, Error> {
        let me = me(cfg, self.told.as_deref()).await?;
        if self.name.as_ref().is_some_and(|name| *name != me.host) {
            return Err(who::changed());
        }
        Ok(me)
    }

    pub fn is_called(&self, name: &str) -> bool {
        let mut known = self.name.iter().chain(&self.told);
        known.any(|known| known.eq_ignore_ascii_case(name))
    }

    /// `me`: who is signed in there, once that is known.
    pub fn asked(&self, me: Option<&Me>) -> Asked {
        let name = me.map(|me| me.host.clone()).or_else(|| self.name.clone());
        Asked {
            name: name
                .or_else(|| self.told.clone())
                .unwrap_or_else(|| guess().0),
            host: self.told.clone(),
            source: self.source(),
            account: me.map(|me| me.login.clone()),
        }
    }
}

/// gh's own host first, then those in `allowed_hosts`, each once; and what kept
/// gh's own from saying its name. Without it an address on it fits no host.
pub(super) async fn hosts(cfg: &Config) -> (Vec<Host>, Option<Error>) {
    let (own, unnamed) = match me(cfg, None).await {
        Ok(me) => (Some(me.host.clone()), None),
        Err(e) => (None, Some(e)),
    };
    let mut all = vec![Host {
        told: None,
        name: own,
    }];
    for host in cfg.allowed_hosts.iter().filter(|h| crate::repo::is_host(h)) {
        let told = host.to_ascii_lowercase();
        // gh's own by its name, and any other by the one it is listed by.
        let there = |known: &Host| match &known.told {
            None => known.is_called(host),
            Some(other) => *other == told,
        };
        if !all.iter().any(there) {
            all.push(Host {
                name: reported().get(&told).cloned(),
                told: Some(told),
            });
        }
    }
    (all, unnamed)
}

/// Asks each listed host that never said what it is called, at the same time.
/// None is told why. The first that didn't answer is given with its error.
pub(super) async fn learn(cfg: &Config, hosts: &mut [Host]) -> Option<(Host, Error)> {
    let mut asking = JoinSet::new();
    for (n, host) in hosts.iter().enumerate() {
        if let (Some(told), None) = (host.told.clone(), &host.name) {
            let cfg = cfg.clone();
            asking.spawn(async move { (n, me(&cfg, Some(&told)).await) });
        }
    }
    let mut failed: Option<(usize, Error)> = None;
    while let Some(answer) = asking.join_next().await {
        match answer {
            Ok((n, Ok(me))) => hosts[n].name = Some(me.host.clone()),
            // One with a port is never read.
            Ok((_, Err(Error::Remote { code, .. }))) if code == "unsupported" => {}
            Ok((n, Err(e))) if failed.as_ref().is_none_or(|(first, _)| n < *first) => {
                failed = Some((n, e));
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "a host could not be asked for its name"),
        }
    }
    failed.map(|(n, e)| (hosts[n].clone(), e))
}
