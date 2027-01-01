//! Quiet hours, in the person's own time zone. The same as those of the
//! harness's notices (#2947).

use chrono::{DateTime, Timelike};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::settings::{MOST_EXCEPT, check_topic};

/// From one time of day to another, over midnight when `to` is the earlier.
/// They hold for ways only: a console is where somebody is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Quiet {
    /// `HH:MM`, 24 hours.
    pub from: String,
    /// `HH:MM`, 24 hours; not quiet any more at this minute.
    pub to: String,
    /// The time zone both are in, by its IANA name, like `Europe/Lisbon`.
    pub time_zone: String,
    /// The topics that get through all the same, as the person set it here. What
    /// an agent noted for a chat, and `urgent`, do not.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub but: Vec<String>,
}

fn minute(time: &str) -> Option<u32> {
    let (hours, minutes) = time.split_once(':')?;
    let two = |part: &str| part.len() == 2 && part.bytes().all(|b| b.is_ascii_digit());
    if !two(hours) || !two(minutes) {
        return None;
    }
    let (hours, minutes): (u32, u32) = (hours.parse().ok()?, minutes.parse().ok()?);
    (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
}

impl Quiet {
    fn hours(&self) -> Result<(u32, u32, chrono_tz::Tz), String> {
        let time = |name: &str, time: &str| {
            minute(time).ok_or_else(|| format!("{name} is a time of day, HH:MM in 24 hours"))
        };
        let (from, to) = (time("from", &self.from)?, time("to", &self.to)?);
        let zone = self.time_zone.parse::<chrono_tz::Tz>();
        let zone =
            zone.map_err(|_| "time_zone is an IANA time zone, like Europe/Lisbon".to_string())?;
        if from == to {
            return Err("from and to are the same time".into());
        }
        Ok((from, to, zone))
    }

    /// As it is kept, or why it is not.
    pub fn checked(self) -> Result<Self, String> {
        self.hours()?;
        if self.but.len() > MOST_EXCEPT {
            return Err(format!("at most {MOST_EXCEPT} topics"));
        }
        self.but.iter().try_for_each(|topic| check_topic(topic))?;
        Ok(self)
    }

    /// Whether `now` (epoch ms) is in them. Hours nobody can read hold nothing
    /// back.
    pub fn hold(&self, now: i64) -> bool {
        let Ok((from, to, zone)) = self.hours() else {
            return false;
        };
        let Some(utc) = DateTime::from_timestamp_millis(now) else {
            return false;
        };
        let local = utc.with_timezone(&zone);
        let at = local.hour() * 60 + local.minute();
        if from < to {
            (from..to).contains(&at)
        } else {
            at >= from || at < to
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet(from: &str, to: &str, zone: &str) -> Quiet {
        Quiet {
            from: from.into(),
            to: to.into(),
            time_zone: zone.into(),
            but: Vec::new(),
        }
    }

    fn at(utc: &str) -> i64 {
        DateTime::parse_from_rfc3339(utc)
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn over_midnight_in_the_persons_own_time() {
        let night = quiet("22:00", "07:30", "Europe/Zurich");
        for (utc, is_quiet) in [
            ("2026-01-10T20:59:00Z", false),
            ("2026-01-10T21:00:00Z", true),
            ("2026-01-11T00:00:00Z", true),
            ("2026-01-11T06:29:59Z", true),
            ("2026-01-11T06:30:00Z", false),
            // An hour earlier by the sun in summer.
            ("2026-07-10T20:00:00Z", true),
            ("2026-07-11T05:30:00Z", false),
        ] {
            assert_eq!(night.hold(at(utc)), is_quiet, "{utc}");
        }
        let lunch = quiet("12:00", "13:00", "UTC");
        assert!(lunch.hold(at("2026-01-10T12:59:00Z")));
        assert!(!lunch.hold(at("2026-01-10T13:00:00Z")));
    }

    /// The night in which the clocks change: 02:30 is there twice, or never.
    #[test]
    fn when_the_clocks_change() {
        let night = quiet("02:15", "02:45", "Europe/Zurich");
        // 25 October 2026, first in summer time and an hour later again.
        assert!(night.hold(at("2026-10-25T00:30:00Z")));
        assert!(night.hold(at("2026-10-25T01:30:00Z")));
        // 29 March 2026: from 02:00 it is 03:00 at once.
        assert!(!night.hold(at("2026-03-29T01:00:00Z")));
        let whole = quiet("01:00", "04:00", "Europe/Zurich");
        assert!(whole.hold(at("2026-03-29T01:30:00Z")));
        assert!(!whole.hold(at("2026-03-29T02:00:00Z")));
    }

    #[test]
    fn hours_nobody_can_read_are_refused_and_hold_nothing_back() {
        for bad in [
            quiet("24:00", "07:00", "UTC"),
            quiet("7:00", "08:00", "UTC"),
            quiet("22:00", "22:00", "UTC"),
            quiet("22:00", "07:00", "Mars/Olympus"),
        ] {
            assert!(!bad.hold(at("2026-01-10T23:00:00Z")), "{bad:?}");
            assert!(bad.checked().is_err());
        }
        let mut topics = quiet("22:00", "07:00", "UTC");
        topics.but = vec!["Not A Topic".into()];
        assert!(topics.checked().is_err());
    }
}
