//! What this worker's own looks may take of a login's hour: those at what a chat
//! watches or a page has open, which nobody called for. GitHub gives a login
//! 5,000 points an hour for all it does, and a worker that uses them up leaves
//! the person's own `gh`, the pages and every other program with nothing. What an
//! agent or a page asks for is not counted here, and never waits for this.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

use chrono::{DateTime, Utc};
use iii_sdk::errors::Error;
use serde_json::Value;
use tokio::time::Instant;

use super::gh::failure;
use super::limit::{self, HOUR, MANY};
use super::who;
use crate::config::Config;

tokio::task_local! {
    static BY_ITSELF: ();
}

/// A look that nobody called for: what it asks GitHub is counted. Not what it
/// hands to another task.
pub(crate) async fn by_itself<T>(look: impl Future<Output = T>) -> T {
    BY_ITSELF.scope((), look).await
}

fn is_by_itself() -> bool {
    BY_ITSELF.try_with(|_| ()).is_ok()
}

struct Hour {
    used: u64,
    /// When GitHub starts it over, by this computer's clock.
    until: DateTime<Utc>,
    /// The same without that clock, which can be set back.
    ends: Instant,
}

impl Hour {
    /// Whichever comes first: time stands still while a computer sleeps.
    fn is_over(&self) -> bool {
        self.until <= Utc::now() || self.ends <= Instant::now()
    }
}

/// In memory: after a restart it starts over.
#[derive(Default)]
struct Hours {
    /// The account that a configuration and a host stood for at the last look.
    whose: HashMap<String, String>,
    /// By account, each of which has an hour of its own.
    of: HashMap<String, Hour>,
}

static HOURS: LazyLock<Mutex<Hours>> = LazyLock::new(Mutex::default);

fn hours() -> MutexGuard<'static, Hours> {
    HOURS.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Hours {
    /// Of whoever the last look was for.
    fn now(&self, cfg: &Config, host: Option<&str>) -> Option<&Hour> {
        let hour = self.of.get(self.whose.get(&limit::key(cfg, host))?);
        hour.filter(|hour| !hour.is_over())
    }

    fn belongs(&mut self, cfg: &Config, host: Option<&str>, account: &str) {
        let key = limit::key(cfg, host);
        if self.whose.len() >= MANY && !self.whose.contains_key(&key) {
            // Any other: the next look for that one says it again.
            if let Some(other) = self.whose.keys().next().cloned() {
                self.whose.remove(&other);
            }
        }
        self.whose.insert(key, account.to_string());
    }
}

/// GitHub answered a request with `data`, which says what it cost where the
/// query asks for that. Any other counts as one point.
pub(super) fn count(cfg: &Config, host: Option<&str>, data: &Value) {
    if !is_by_itself() {
        return;
    }
    let rate = &data["rateLimit"];
    let now = Utc::now();
    let latest = now + HOUR;
    let reset = rate["resetAt"].as_str();
    let reset = reset.and_then(|at| DateTime::parse_from_rfc3339(at).ok());
    let reset = reset.map(|at| at.with_timezone(&Utc));
    // A time that is over already comes from a clock that is wrong here.
    let until = reset
        .filter(|at| *at > now)
        .map_or(latest, |at| at.min(latest));
    let ends = Instant::now() + (until - now).to_std().unwrap_or_default();
    let mut hours = hours();
    if hours.of.len() >= MANY {
        hours.of.retain(|_, hour| !hour.is_over());
    }
    let key = limit::key(cfg, host);
    // Until a look says whose they are, they are nobody's.
    let account = hours.whose.entry(key.clone()).or_insert(key).clone();
    let new = || Hour {
        used: 0,
        until,
        ends,
    };
    let hour = hours.of.entry(account).or_insert_with(new);
    if hour.is_over() {
        *hour = new();
    }
    hour.used += rate["cost"].as_u64().unwrap_or(1);
    // The first request may not have said when.
    hour.until = hour.until.min(until);
    hour.ends = hour.ends.min(ends);
}

/// The points that the looks have used in this hour.
pub(crate) fn used(cfg: &Config, host: Option<&str>) -> u64 {
    hours().now(cfg, host).map_or(0, |hour| hour.used)
}

/// The looks have used all that they may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UsedUp {
    /// When they go on.
    pub until: DateTime<Utc>,
    most: u64,
}

impl UsedUp {
    fn reason(&self) -> String {
        format!(
            "This worker's looks have used the {} points an hour that `max_look_points_per_hour` lets them have.",
            self.most
        )
    }

    /// What a person reads.
    pub fn in_words(&self) -> String {
        let at = self.until.format("%H:%M");
        format!("{} They go on at {at} UTC.", self.reason())
    }
}

/// Whether the looks have used all that they may, for whoever the last one was.
pub(crate) fn used_up(cfg: &Config, host: Option<&str>) -> Option<UsedUp> {
    let hours = hours();
    let most = cfg.max_look_points_per_hour;
    let hour = hours.now(cfg, host).filter(|hour| hour.used >= most)?;
    Some(UsedUp {
        until: hour.until,
        most,
    })
}

/// The same for a look at what `account` can see: each login has its own hour.
pub(crate) fn used_up_by(cfg: &Config, host: Option<&str>, account: &str) -> Option<UsedUp> {
    hours().belongs(cfg, host, account);
    used_up(cfg, host)
}

/// Refuses what nobody asked for while the looks have used all that they may, or
/// only the part that is kept for a person is left. A request that has begun
/// ends, so it can be a few points more.
pub(crate) fn spare(cfg: &Config, host: Option<&str>, account: &str) -> Result<(), Error> {
    let known = limit::is_known(cfg, host);
    let left = limit::spare(cfg, host, account);
    if let Some(used_up) = used_up_by(cfg, host, account) {
        return Err(failure("rate_limited", used_up.in_words()));
    }
    // It may have been said to another login. Then the answer to this one says
    // how it is.
    if known { left } else { Ok(()) }
}

/// The same as [`spare`] in a look by itself, and in a call as [`limit::spare`].
pub(crate) fn spare_here(cfg: &Config, host: Option<&str>, account: &str) -> Result<(), Error> {
    if is_by_itself() {
        spare(cfg, host, account)
    } else {
        limit::spare(cfg, host, account)
    }
}

/// Whether the next request may go out, for whoever gh is signed in as now. A
/// call never waits.
pub(crate) async fn may_ask(cfg: &Config, host: Option<&str>) -> bool {
    if !is_by_itself() {
        return true;
    }
    // Without a name for it, it is an account of its own.
    let account = who::account(cfg, host).await;
    let account = account.map(|account| account.key).unwrap_or_default();
    spare(cfg, host, &account).is_ok()
}

/// Why no look is made now, and until when.
pub(crate) fn waits(cfg: &Config, host: Option<&str>) -> Option<String> {
    let own = used_up(cfg, host).map(|own| (own.until, own.reason()));
    let hold = limit::until(cfg, host).map(|hold| (hold.until, hold.reason().to_string()));
    let waits = [own, hold].into_iter().flatten();
    let (until, why) = waits.max_by_key(|(until, _)| *until)?;
    let at = until.format("%H:%M");
    Some(format!("No look at GitHub until {at} UTC. {why}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeDelta;
    use serde_json::json;
    use std::time::Duration;

    /// Each test has accounts of its own too: one has the same hour in all of them.
    fn login(token: &str) -> Config {
        Config {
            token: token.into(),
            max_look_points_per_hour: 10,
            ..Config::default()
        }
    }

    fn says(cost: u64, remaining: u64, reset: DateTime<Utc>) -> Value {
        json!({ "rateLimit": { "limit": 5000, "remaining": remaining, "cost": cost, "resetAt": reset.to_rfc3339() } })
    }

    // Prevents: what somebody asks for using up the points of the looks.
    #[tokio::test]
    async fn only_a_look_by_itself_counts() {
        let cfg = login("budget-test-1");
        let soon = Utc::now() + TimeDelta::minutes(20);
        assert!(spare(&cfg, None, "mia").is_ok());
        count(&cfg, None, &says(10, 4000, soon));
        assert_eq!(used(&cfg, None), 0);
        by_itself(async {
            count(&cfg, None, &says(8, 4000, soon));
            // It does not say what it cost.
            count(&cfg, None, &json!({ "viewer": {} }));
        })
        .await;
        assert_eq!(used(&cfg, None), 9);
        assert_eq!(waits(&cfg, None), None);
        by_itself(async { count(&cfg, None, &says(5, 4000, soon)) }).await;
        assert!(spare(&cfg, None, "mia").is_err());
        assert!(spare_here(&cfg, None, "mia").is_ok(), "a call goes on");
        let why = waits(&cfg, None).unwrap();
        assert!(why.contains(&soon.format("%H:%M UTC").to_string()), "{why}");
        assert!(why.contains("the 10 points"), "{why}");
        // Another host has an hour of its own.
        assert!(spare(&cfg, Some("ghe.example.com"), "mia of ghe").is_ok());
    }

    // Prevents: one login that waits for the hour of another, and one that gets a
    // second hour by signing in again.
    #[tokio::test]
    async fn each_login_has_its_own_hour() {
        let cfg = login("budget-test-5");
        let soon = Utc::now() + TimeDelta::minutes(20);
        assert!(spare(&cfg, None, "ana").is_ok());
        by_itself(async { count(&cfg, None, &says(10, 4000, soon)) }).await;
        assert!(spare(&cfg, None, "ana").is_err());
        assert!(spare(&cfg, None, "leo").is_ok());
        assert_eq!((used(&cfg, None), waits(&cfg, None)), (0, None));
        assert!(spare(&cfg, None, "ana").is_err());
        assert_eq!(used(&cfg, None), 10);
    }

    // Prevents: a login that is held by what GitHub said to nobody knows whom.
    #[tokio::test]
    async fn one_look_finds_out_whose_last_tenth_it_is() {
        let cfg = login("budget-test-6");
        let soon = Utc::now() + TimeDelta::minutes(20);
        let little = says(1, 100, soon);
        limit::saw(&cfg, None, &little);
        assert!(spare(&cfg, None, "rui").is_ok());
        limit::saw(&cfg, None, &little);
        assert!(spare(&cfg, None, "rui").is_err());
        assert!(spare(&cfg, None, "eva").is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn the_hour_ends_when_github_starts_it_over() {
        let cfg = login("budget-test-2");
        assert!(spare(&cfg, None, "budget-test-2").is_ok());
        by_itself(async {
            // The first one does not say when that is.
            count(&cfg, None, &Value::Null);
            let reset = Utc::now() + TimeDelta::minutes(20);
            count(&cfg, None, &says(9, 4000, reset));
        })
        .await;
        tokio::time::advance(Duration::from_secs(19 * 60)).await;
        assert!(used_up(&cfg, None).is_some());
        tokio::time::advance(Duration::from_secs(61)).await;
        assert_eq!(used_up(&cfg, None), None);
        assert_eq!(used(&cfg, None), 0);
    }

    // Prevents: a wrong clock that stops the looks for days, or not at all.
    #[tokio::test(start_paused = true)]
    async fn a_wrong_clock_makes_it_an_hour() {
        for (token, days) in [("budget-test-3", 2), ("budget-test-4", -2)] {
            let cfg = login(token);
            let reset = Utc::now() + TimeDelta::days(days);
            assert!(spare(&cfg, None, token).is_ok());
            by_itself(async { count(&cfg, None, &says(10, 4000, reset)) }).await;
            tokio::time::advance(Duration::from_secs(59 * 60)).await;
            assert!(used_up(&cfg, None).is_some(), "{days}");
            tokio::time::advance(Duration::from_secs(61)).await;
            assert_eq!(used_up(&cfg, None), None, "{days}");
        }
    }
}
