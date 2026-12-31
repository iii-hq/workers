//! Moments as people choose them, "tomorrow at 9:00", and as they read them.
//!
//! In the zone of the page that asks, not of this machine: a worker can run on
//! a computer elsewhere. The app has no zones of its own, so both pages ask here.

use std::collections::BTreeSet;

use chrono::{DateTime, Datelike, Days, MappedLocalTime, NaiveDate, NaiveDateTime, NaiveTime};
use chrono_tz::Tz;
use iii_chat_protocol::{ChatError, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
/// A time that is picked is at least this far away.
const SOONEST: i64 = 5 * MINUTE;
/// What a date and time field takes and gives.
const LOCAL: &str = "%Y-%m-%dT%H:%M";

/// What the moment is for: each has its usual ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// A message goes out.
    Send,
    /// A reminder is due.
    Remind,
    /// Notices come again.
    Pause,
    /// A status goes away.
    Status,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Moment {
    /// In milliseconds.
    pub at: i64,
    /// The same in the zone that was asked for, `2027-01-14T08:30`, as a date and time field takes it.
    pub local: String,
    /// As in a sentence: "tomorrow at 9:00".
    pub words: String,
}

/// One of the usual moments. `moment` is null for "Don't clear".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Choice {
    pub label: String,
    pub moment: Option<Moment>,
}

/// One day of a conversation, from its first moment to the first one of the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Day {
    pub from: i64,
    pub to: i64,
    /// "Today", "Yesterday", "Thursday 14 January".
    pub label: String,
}

/// Now, where somebody is.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    pub now: i64,
    zone: Tz,
    /// 9:00 AM and not 9:00.
    twelve: bool,
}

fn nine() -> NaiveTime {
    NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default()
}

impl Clock {
    pub fn new(now: i64, zone: &str, twelve: bool) -> Res<Self> {
        let zone = zone
            .parse()
            .map_err(|_| ChatError::invalid(format!("\"{zone}\" is not a time zone")))?;
        Ok(Self { now, zone, twelve })
    }

    fn there(&self, at: i64) -> DateTime<Tz> {
        DateTime::from_timestamp_millis(at)
            .unwrap_or_default()
            .with_timezone(&self.zone)
    }

    pub fn today(&self) -> NaiveDate {
        self.day_of(self.now)
    }

    pub fn day_of(&self, at: i64) -> NaiveDate {
        self.there(at).date_naive()
    }

    /// The moment a clock on the wall shows this. Shown twice, when it is set back: the first. Never shown, when it is
    /// set forward: as much later as it was set, so 2:30 is 3:30 that night.
    pub fn at(&self, wall: NaiveDateTime) -> i64 {
        let found = match wall.and_local_timezone(self.zone) {
            MappedLocalTime::Single(at) | MappedLocalTime::Ambiguous(at, _) => Some(at),
            MappedLocalTime::None => (wall - chrono::Duration::days(1))
                .and_local_timezone(self.zone)
                .earliest()
                .map(|before| before + chrono::Duration::days(1)),
        };
        found.map_or(self.now, |at| at.timestamp_millis())
    }

    /// This many days from today.
    fn day(&self, days: u64) -> NaiveDate {
        let today = self.today();
        today.checked_add_days(Days::new(days)).unwrap_or(today)
    }

    /// The Monday after today.
    fn monday(&self) -> NaiveDate {
        self.day(u64::from(7 - self.today().weekday().num_days_from_monday()))
    }

    /// `9:00`, or `9:00 AM`.
    pub fn time(&self, at: i64) -> String {
        let form = if self.twelve { "%-I:%M %p" } else { "%-H:%M" };
        self.there(at).format(form).to_string()
    }

    /// A day as a filter has it: "today", "1 December", "1 December 2025".
    pub fn date(&self, day: NaiveDate) -> String {
        let today = self.today();
        match (day - today).num_days() {
            0 => "today".to_owned(),
            -1 => "yesterday".to_owned(),
            _ if day.year() == today.year() => day.format("%-d %B").to_string(),
            _ => day.format("%-d %B %Y").to_string(),
        }
    }

    /// As in a sentence: "today at 15:20", "on Thursday 14 January at 8:30".
    pub fn words(&self, at: i64) -> String {
        let (day, today) = (self.there(at).date_naive(), self.today());
        let day = match (day - today).num_days() {
            0 => "today".to_owned(),
            1 => "tomorrow".to_owned(),
            -1 => "yesterday".to_owned(),
            _ if day.year() == today.year() => day.format("on %A %-d %B").to_string(),
            _ => day.format("on %A %-d %B %Y").to_string(),
        };
        format!("{day} at {}", self.time(at))
    }

    /// The same after "until": "15:20", "midnight", "tomorrow at 9:00", "Thursday 14 January at 8:30".
    pub fn until(&self, at: i64) -> String {
        if at == self.at(self.day(1).and_time(NaiveTime::MIN)) {
            return "midnight".to_owned();
        }
        let words = self.words(at);
        let bare = words.strip_prefix("today at ");
        let bare = bare.or_else(|| words.strip_prefix("on "));
        bare.unwrap_or(&words).to_owned()
    }

    /// Beside something that was said: "9:41" today, else "yesterday at 9:41".
    pub fn brief(&self, at: i64) -> String {
        if self.there(at).date_naive() == self.today() {
            return self.time(at);
        }
        let words = self.words(at);
        words.strip_prefix("on ").unwrap_or(&words).to_owned()
    }

    /// The days that these moments are in, each once, the first one first.
    pub fn days(&self, moments: &[i64]) -> Vec<Day> {
        let days: BTreeSet<NaiveDate> = moments
            .iter()
            .map(|at| self.there(*at).date_naive())
            .collect();
        let midnight = |day: NaiveDate| self.at(day.and_time(NaiveTime::MIN));
        let label = |day: NaiveDate| match (self.today() - day).num_days() {
            0 => "Today".to_owned(),
            1 => "Yesterday".to_owned(),
            _ if day.year() == self.today().year() => day.format("%A %-d %B").to_string(),
            _ => day.format("%A %-d %B %Y").to_string(),
        };
        days.into_iter()
            .map(|day| Day {
                from: midnight(day),
                to: midnight(day.succ_opt().unwrap_or(day)),
                label: label(day),
            })
            .collect()
    }

    pub fn moment(&self, at: i64) -> Moment {
        Moment {
            at,
            local: self.there(at).format(LOCAL).to_string(),
            words: self.words(at),
        }
    }

    /// What stands in a date and time field.
    pub fn read(&self, local: &str) -> Res<Moment> {
        let wall = NaiveDateTime::parse_from_str(local, LOCAL)
            .map_err(|_| ChatError::invalid("local is like 2027-01-14T08:30"))?;
        Ok(self.moment(self.at(wall)))
    }

    /// The earliest time to pick: some minutes from now, on a full five.
    pub fn soonest(&self) -> Moment {
        let step = 5 * MINUTE;
        self.moment((self.now + SOONEST + step - 1) / step * step)
    }

    /// Where a field to pick a time in begins.
    pub fn tomorrow(&self) -> Moment {
        self.moment(self.at(self.day(1).and_time(nine())))
    }

    pub fn choices(&self, purpose: Purpose) -> Vec<Choice> {
        let choice = |label: &str, at: i64| Choice {
            label: label.to_owned(),
            moment: Some(self.moment(at)),
        };
        let after = |label: &str, time: i64| choice(label, self.now + time);
        let midnight = |day: NaiveDate| self.at(day.and_time(NaiveTime::MIN));
        // On a Sunday they are the same day.
        let mornings = || {
            let nine_words = self.time(self.at(self.day(1).and_time(nine())));
            let monday = (self.monday() != self.day(1)).then(|| {
                choice(
                    &format!("Monday at {nine_words}"),
                    self.at(self.monday().and_time(nine())),
                )
            });
            [choice(
                &format!("Tomorrow at {nine_words}"),
                self.tomorrow().at,
            )]
            .into_iter()
            .chain(monday)
        };
        match purpose {
            Purpose::Send => mornings().collect(),
            Purpose::Remind => [
                after("In 20 minutes", 20 * MINUTE),
                after("In 1 hour", HOUR),
                after("In 3 hours", 3 * HOUR),
            ]
            .into_iter()
            .chain(mornings())
            .collect(),
            Purpose::Pause => vec![
                after("30 minutes", 30 * MINUTE),
                after("1 hour", HOUR),
                after("2 hours", 2 * HOUR),
                choice("Until tomorrow", self.tomorrow().at),
            ],
            Purpose::Status => vec![
                after("30 minutes", 30 * MINUTE),
                after("1 hour", HOUR),
                after("4 hours", 4 * HOUR),
                choice("Today", midnight(self.day(1))),
                choice("This week", midnight(self.monday())),
                Choice {
                    label: "Don't clear".to_owned(),
                    moment: None,
                },
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(utc: &str) -> i64 {
        utc.parse::<DateTime<chrono::Utc>>()
            .unwrap()
            .timestamp_millis()
    }

    fn clock(now: &str, zone: &str) -> Clock {
        Clock::new(at(now), zone, false).unwrap()
    }

    fn labels(clock: &Clock, purpose: Purpose) -> Vec<String> {
        clock
            .choices(purpose)
            .into_iter()
            .map(|c| c.label)
            .collect()
    }

    #[test]
    fn a_moment_is_said_where_the_person_is() {
        // 23:30 on Wednesday in São Paulo; Thursday already in Lisbon.
        let here = clock("2026-12-31T02:30:00Z", "America/Sao_Paulo");
        assert_eq!(here.words(at("2026-12-31T02:45:00Z")), "today at 23:45");
        assert_eq!(here.words(at("2026-12-31T12:00:00Z")), "tomorrow at 9:00");
        assert_eq!(here.words(at("2026-12-30T02:00:00Z")), "yesterday at 23:00");
        assert_eq!(
            here.words(at("2027-01-14T11:30:00Z")),
            "on Thursday 14 January 2027 at 8:30"
        );
        let there = clock("2026-12-31T02:30:00Z", "Europe/Lisbon");
        assert_eq!(there.words(at("2026-12-31T02:45:00Z")), "today at 2:45");
        let twelve = Clock::new(at("2026-06-01T12:00:00Z"), "UTC", true).unwrap();
        assert_eq!(
            twelve.words(at("2026-06-03T13:05:00Z")),
            "on Wednesday 3 June at 1:05 PM"
        );
        assert_eq!(here.until(at("2026-12-31T02:45:00Z")), "23:45");
        assert_eq!(here.until(at("2026-12-31T03:00:00Z")), "midnight");
        assert_eq!(here.until(at("2026-12-31T12:00:00Z")), "tomorrow at 9:00");
        assert_eq!(
            here.until(at("2027-01-14T11:30:00Z")),
            "Thursday 14 January 2027 at 8:30"
        );
        assert!(Clock::new(0, "Mars/Olympus", false).is_err());
    }

    #[test]
    fn the_days_of_a_conversation() {
        // Wednesday, 14:20 in São Paulo.
        let here = clock("2026-12-30T17:20:00Z", "America/Sao_Paulo");
        let said = [
            "2026-12-30T12:41:00Z",
            "2026-12-30T02:59:00Z",
            "2026-12-30T03:00:00Z",
            "2025-12-24T12:00:00Z",
        ];
        let days = here.days(&said.map(at));
        let labels: Vec<_> = days.iter().map(|d| d.label.as_str()).collect();
        assert_eq!(labels, ["Wednesday 24 December 2025", "Yesterday", "Today"]);
        assert_eq!(days[1].to, at("2026-12-30T03:00:00Z"));
        assert_eq!(days[2].from, days[1].to);
        assert_eq!(here.brief(at(said[0])), "9:41");
        assert_eq!(here.brief(at(said[1])), "yesterday at 23:59");
        assert_eq!(
            here.brief(at("2026-12-21T12:05:00Z")),
            "Monday 21 December at 9:05"
        );
    }

    #[test]
    fn the_usual_moments() {
        let wednesday = clock("2026-12-30T17:20:00Z", "America/Sao_Paulo");
        assert_eq!(
            labels(&wednesday, Purpose::Send),
            ["Tomorrow at 9:00", "Monday at 9:00"]
        );
        let remind = wednesday.choices(Purpose::Remind);
        assert_eq!(remind.len(), 5);
        let words = |c: &Choice| c.moment.as_ref().unwrap().words.clone();
        assert_eq!(words(&remind[0]), "today at 14:40");
        assert_eq!(words(&remind[4]), "on Monday 4 January 2027 at 9:00");
        let status = wednesday.choices(Purpose::Status);
        assert_eq!(words(&status[3]), "tomorrow at 0:00");
        assert_eq!(status[5].moment, None);

        let sunday = clock("2027-01-03T12:00:00Z", "America/Sao_Paulo");
        assert_eq!(labels(&sunday, Purpose::Send), ["Tomorrow at 9:00"]);
        let monday = clock("2027-01-04T12:00:00Z", "America/Sao_Paulo");
        let next = monday.choices(Purpose::Send)[1].moment.clone().unwrap();
        assert_eq!(next.local, "2027-01-11T09:00");
    }

    /// Clocks go forward in Lisbon on 28 March 2027 at 1:00, and back on 31 October at 2:00.
    #[test]
    fn clocks_that_are_set() {
        let spring = clock("2027-03-27T12:00:00Z", "Europe/Lisbon");
        assert_eq!(spring.tomorrow().at, at("2027-03-28T08:00:00Z"));
        let never = spring.read("2027-03-28T01:30").unwrap();
        assert_eq!(never.local, "2027-03-28T02:30");
        let autumn = clock("2027-10-30T12:00:00Z", "Europe/Lisbon");
        let twice = autumn.read("2027-10-31T01:30").unwrap();
        assert_eq!(twice.at, at("2027-10-31T00:30:00Z"));
    }

    #[test]
    fn a_picked_time() {
        let clock = clock("2026-12-30T17:21:10Z", "America/Sao_Paulo");
        assert_eq!(clock.soonest().local, "2026-12-30T14:30");
        assert_eq!(
            clock.read("2027-01-14T08:30").unwrap(),
            Moment {
                at: at("2027-01-14T11:30:00Z"),
                local: "2027-01-14T08:30".into(),
                words: "on Thursday 14 January 2027 at 8:30".into(),
            }
        );
        for wrong in ["", "tomorrow", "2027-02-30T10:00", "2027-01-14"] {
            assert!(clock.read(wrong).is_err(), "{wrong}");
        }
    }
}
