//! What is left of a login's points for this hour, as the last answer said it,
//! whoever asked. The last tenth is for what a person does: what only keeps a
//! screen up to date asks [`spare`] first and stops there.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use iii_sdk::errors::Error;
use serde_json::Value;
use tokio::time::Instant;

use super::gh::{Rate, failure, rest};
use super::who::digest;
use crate::config::Config;

/// GitHub asks to be left alone for a minute at least when it refuses for
/// another reason than the hour's points.
const PAUSE: TimeDelta = TimeDelta::minutes(1);
pub(super) const HOUR: TimeDelta = TimeDelta::minutes(60);
/// How long the last tenth is left alone when this computer's clock is so far
/// ahead that the hour seems to be over: then one read asks how it is.
const CLOCK_AHEAD: TimeDelta = TimeDelta::minutes(5);
/// Asked again after this when it failed.
const AFTER_FAILURE: Duration = Duration::from_secs(60);
/// Logins and hosts remembered at once. The tests run beside each other, each with
/// a login and a clock of its own: none of them is to forget one of another.
pub(super) const MANY: usize = if cfg!(test) { 10_000 } else { 16 };

/// Why lists and refreshes wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// No more than a tenth of the hour's points is left.
    Hour,
    /// GitHub refused although there are points left.
    Secondary,
    /// GitHub refused, and what is left could not be asked for.
    Refused,
}

/// Until when lists and refreshes wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hold {
    /// By this computer's clock.
    pub until: DateTime<Utc>,
    why: Why,
}

impl Hold {
    pub fn reason(&self) -> &'static str {
        match self.why {
            Why::Hour => "GitHub's hourly limit for this login is nearly used up.",
            Why::Secondary => "GitHub asks for a pause: its secondary limit, not the hourly one.",
            Why::Refused => "GitHub allows no more for the moment.",
        }
    }

    /// What a person reads.
    pub fn in_words(&self) -> String {
        let why = self.reason();
        let at = self.until.format("%H:%M");
        format!("{why} Lists and refreshes go on at {at} UTC.")
    }
}

struct Left {
    hold: Option<Hold>,
    /// When GitHub said so, and how long it is to last from then on.
    said: Instant,
    lasts: Duration,
    /// Whose points these are, once somebody who knows it has asked.
    account: Option<String>,
}

impl Left {
    /// It is over at that time or after that long, whichever comes first: the
    /// clock can be set back, and time stands still while a computer sleeps.
    fn hold(&self) -> Option<Hold> {
        let hold = self.hold.filter(|hold| hold.until > Utc::now());
        hold.filter(|_| self.said.elapsed() < self.lasts)
    }
}

static LEFT: LazyLock<Mutex<HashMap<String, Left>>> = LazyLock::new(Mutex::default);

fn left() -> MutexGuard<'static, HashMap<String, Left>> {
    LEFT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn key(cfg: &Config, host: Option<&str>) -> String {
    digest(&[&cfg.gh_bin(), host.unwrap_or_default(), &cfg.token])
}

fn keep(cfg: &Config, host: Option<&str>, hold: Option<Hold>) {
    let mut left = left();
    let key = key(cfg, host);
    let account = left.remove(&key).and_then(|before| before.account);
    put(&mut left, key, hold, account);
}

fn put(left: &mut HashMap<String, Left>, key: String, hold: Option<Hold>, account: Option<String>) {
    if left.len() >= MANY && !left.contains_key(&key) {
        let oldest = left.iter().min_by_key(|(_, known)| known.said);
        if let Some(oldest) = oldest.map(|(key, _)| key.clone()) {
            left.remove(&oldest);
        }
    }
    let lasts = hold.and_then(|hold| (hold.until - Utc::now()).to_std().ok());
    let now = Left {
        hold,
        said: Instant::now(),
        lasts: lasts.unwrap_or_default(),
        account,
    };
    left.insert(key, now);
}

/// Takes in what an answer says is left, when it says it.
pub(crate) fn saw(cfg: &Config, host: Option<&str>, data: &Value) {
    if let Some(rate) = Rate::read(data) {
        keep(cfg, host, low(&rate, Utc::now()));
    }
}

/// Until the hour starts over, when no more than a tenth of it is left. GitHub
/// says a time within the hour. When this computer's clock is so wrong that it
/// is over already, or later than that, the clock cannot tell when it is.
fn low(rate: &Rate, now: DateTime<Utc>) -> Option<Hold> {
    if rate.remaining * 10 > rate.limit {
        return None;
    }
    let reset = DateTime::parse_from_rfc3339(&rate.reset_at).ok()?;
    let reset = reset.with_timezone(&Utc);
    let until = if reset <= now {
        now + CLOCK_AHEAD
    } else {
        reset.min(now + HOUR)
    };
    Some(Hold {
        until,
        why: Why::Hour,
    })
}

/// Until when lists and refreshes wait, if they do.
pub(crate) fn until(cfg: &Config, host: Option<&str>) -> Option<Hold> {
    left().get(&key(cfg, host))?.hold()
}

/// Refuses while only the part that is kept for a person is left. `account`:
/// who asks, since another login has an hour of its own.
pub(crate) fn spare(cfg: &Config, host: Option<&str>, account: &str) -> Result<(), Error> {
    let mut left = left();
    let key = key(cfg, host);
    let before = left.get(&key);
    let theirs = before.filter(|known| known.account.as_deref().is_none_or(|was| was == account));
    let hold = theirs.and_then(Left::hold);
    if let Some(known) = left.get_mut(&key).filter(|_| hold.is_some()) {
        known.account = Some(account.to_string());
    } else {
        // What GitHub says next is about them.
        put(&mut left, key, None, Some(account.to_string()));
    }
    match hold {
        Some(hold) => Err(failure("rate_limited", hold.in_words())),
        None => Ok(()),
    }
}

/// Whether it is known whose points were left the last time.
pub(super) fn is_known(cfg: &Config, host: Option<&str>) -> bool {
    let left = left();
    let known = left.get(&key(cfg, host));
    known.is_some_and(|known| known.account.is_some())
}

/// How long to leave GitHub alone after it did not answer.
pub(crate) fn pause(cfg: &Config, host: Option<&str>) -> Duration {
    let hold = until(cfg, host);
    let left = hold.and_then(|hold| (hold.until - Utc::now()).to_std().ok());
    left.unwrap_or_default().max(AFTER_FAILURE)
}

/// What a read came to. When GitHub refused it for its limit, until when is
/// known afterwards.
pub(crate) async fn noted<T>(
    cfg: &Config,
    host: Option<&str>,
    read: Result<T, Error>,
) -> Result<T, Error> {
    if matches!(&read, Err(Error::Remote { code, .. }) if code == "rate_limited") {
        refused(cfg, host).await;
    }
    read
}

/// GitHub refused for its limit: asks when it is over, unless that is known.
/// The question costs nothing.
async fn refused(cfg: &Config, host: Option<&str>) {
    if until(cfg, host).is_some() {
        return;
    }
    let known = rest(cfg, host, "rate_limit").await.ok();
    let rate = known.and_then(|said| {
        let points = &said["resources"]["graphql"];
        let reset = DateTime::from_timestamp(points["reset"].as_i64()?, 0)?;
        Some(Rate {
            limit: points["limit"].as_u64()?,
            remaining: points["remaining"].as_u64()?,
            reset_at: reset.to_rfc3339_opts(SecondsFormat::Secs, true),
        })
    });
    let now = Utc::now();
    let hour = rate.as_ref().and_then(|rate| low(rate, now));
    let hold = hour.unwrap_or(Hold {
        until: now + PAUSE,
        why: if rate.is_some() {
            Why::Secondary
        } else {
            Why::Refused
        },
    });
    keep(cfg, host, Some(hold));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn login(token: &str) -> Config {
        Config {
            token: token.into(),
            ..Config::default()
        }
    }

    fn says(remaining: u64, reset: DateTime<Utc>) -> Value {
        json!({ "rateLimit": { "limit": 5000, "remaining": remaining, "resetAt": reset.to_rfc3339() } })
    }

    #[test]
    fn the_last_tenth_is_kept_for_a_person() {
        let cfg = login("limit-test-1");
        let soon = Utc::now() + TimeDelta::minutes(20);
        assert!(spare(&cfg, None, "ana").is_ok(), "nothing is known yet");
        saw(&cfg, None, &says(501, soon));
        assert!(spare(&cfg, None, "ana").is_ok());
        assert_eq!(until(&cfg, None), None);
        saw(&cfg, None, &says(500, soon));
        let Err(Error::Remote { code, message, .. }) = spare(&cfg, None, "ana") else {
            panic!("a list went on");
        };
        assert_eq!(code, "rate_limited");
        assert!(message.contains(&soon.format("%H:%M UTC").to_string()));
        assert_eq!(until(&cfg, None).map(|hold| hold.until), Some(soon));
        // Of another host, and an answer that does not say it.
        assert!(spare(&cfg, Some("ghe.example.com"), "ana").is_ok());
        saw(&cfg, None, &json!({ "viewer": {} }));
        assert!(spare(&cfg, None, "ana").is_err());
        // The hour is over.
        saw(&cfg, None, &says(4990, Utc::now() + TimeDelta::hours(1)));
        assert!(spare(&cfg, None, "ana").is_ok());
    }

    /// The time is GitHub's, and this computer's clock may be days behind it or
    /// ahead of it.
    #[test]
    fn a_wrong_clock_makes_no_pause_of_hours_and_none_of_nothing() {
        let now = Utc::now();
        let waits = |reset: DateTime<Utc>| {
            let rate = Rate::read(&says(10, reset)).unwrap();
            low(&rate, now).map(|hold| (hold.until - now).num_minutes())
        };
        assert_eq!(waits(now + TimeDelta::minutes(20)), Some(20));
        assert_eq!(waits(now + TimeDelta::days(1)), Some(60));
        assert_eq!(waits(now - TimeDelta::hours(3)), Some(5));
    }

    /// The clock is set back while the hour goes on: here it stands still.
    #[tokio::test(start_paused = true)]
    async fn when_the_hour_is_over_nothing_waits() {
        let cfg = login("limit-test-3");
        saw(&cfg, None, &says(10, Utc::now() + TimeDelta::minutes(50)));
        tokio::time::advance(Duration::from_secs(49 * 60)).await;
        assert!(spare(&cfg, None, "ana").is_err());
        tokio::time::advance(Duration::from_secs(60)).await;
        assert!(spare(&cfg, None, "ana").is_ok());
        assert_eq!(until(&cfg, None), None);
        assert_eq!(pause(&cfg, None), AFTER_FAILURE);
    }

    #[test]
    fn another_login_has_an_hour_of_its_own() {
        let cfg = login("limit-test-2");
        saw(&cfg, None, &says(3, Utc::now() + TimeDelta::minutes(20)));
        assert!(spare(&cfg, None, "ana").is_err());
        assert!(spare(&cfg, None, "leo").is_ok());
        assert_eq!(until(&cfg, None), None);
    }
}
