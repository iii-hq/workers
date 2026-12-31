//! Moments as people choose them, "tomorrow at 9:00", and as they read them.
//!
//! In the zone of the page that asks, not of this machine: a worker can run on
//! a computer elsewhere. The app has no zones of its own, so both pages ask here.

use std::collections::BTreeSet;

use chrono::{
    DateTime, Datelike, Days, MappedLocalTime, Month, NaiveDate, NaiveDateTime, NaiveTime, Weekday,
};
use chrono_tz::Tz;
use iii_chat_protocol::{ChatError, MAX_TIME, Res};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// What is typed can be this far away.
const FARTHEST_DAYS: i64 = 2 * 366;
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
        // A little before the last one there is: the time of a zone can be ahead.
        DateTime::from_timestamp_millis(at.clamp(0, MAX_TIME - DAY))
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

/* what a person types */

/// What to say when no moment is found in what was typed.
pub const SAY_WHEN: &str = "Say when, like: in 20 minutes, at 15:30, tomorrow at 9, monday.";

fn say_when() -> ChatError {
    ChatError::invalid(SAY_WHEN)
}

/// A day as it is typed. What stands for a time in it, "tonight", is kept beside.
struct NamedDay {
    date: NaiveDate,
    /// It says nothing without a time.
    needs_time: bool,
}

/// `20`, `an`: how many. Not more than people mean.
fn count(word: &str) -> Option<i64> {
    match word {
        "a" | "an" | "one" => Some(1),
        _ if word.len() <= 4 && word.bytes().all(|b| b.is_ascii_digit()) => word.parse().ok(),
        _ => None,
    }
}

/// How long one of these is.
fn unit(word: &str) -> Option<i64> {
    Some(match word {
        "m" | "min" | "mins" | "minute" | "minutes" => MINUTE,
        "h" | "hr" | "hrs" | "hour" | "hours" => HOUR,
        "d" | "day" | "days" => DAY,
        "w" | "week" | "weeks" => 7 * DAY,
        _ => return None,
    })
}

/// `1h30m` as `1 h 30 m`, so that it reads like the words.
fn apart(words: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in words {
        let mut last = None;
        for c in word.chars() {
            let digit = c.is_ascii_digit();
            match out.last_mut().filter(|_| last == Some(digit)) {
                Some(part) => part.push(c),
                None => out.push(c.to_string()),
            }
            last = Some(digit);
        }
    }
    out
}

/// How long: "20 minutes", "1h", "1h30", "an hour and 10 minutes", "half an hour".
fn length(words: &[&str]) -> Option<i64> {
    if words == ["half", "an", "hour"] {
        return Some(30 * MINUTE);
    }
    let words = apart(words);
    let mut words = words.iter().map(String::as_str).peekable();
    let (mut total, mut last) = (0, None);
    while let Some(word) = words.next() {
        if word == "and" && last.is_some() && words.peek().is_some() {
            continue;
        }
        let many = count(word)?;
        last = Some(match words.next() {
            Some(word) => unit(word)?,
            // 1h30
            None if last == Some(HOUR) => MINUTE,
            None => return None,
        });
        total += many * last?;
    }
    (total > 0 && total <= FARTHEST_DAYS * DAY).then_some(total)
}

/// `9`, `9:30`, `9pm`, `21h`: `bare` when it is a number that could be anything.
fn time(word: &str) -> Option<(NaiveTime, bool)> {
    match word {
        "noon" => return Some((NaiveTime::from_hms_opt(12, 0, 0)?, false)),
        "midnight" => return Some((NaiveTime::MIN, false)),
        _ => {}
    }
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '.');
    let half = word[digits.len()..].replace('.', "");
    let (hour, minute) = digits.split_once(':').unwrap_or((digits, ""));
    let number = |text: &str| -> Option<u32> {
        let fits = (1..=2).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_digit());
        fits.then(|| text.parse().ok()).flatten()
    };
    let minutes = match minute {
        "" if digits.contains(':') => return None,
        "" => 0,
        // 9:5 is no time.
        minute if minute.len() == 2 => number(minute)?,
        _ => return None,
    };
    let hour = match (number(hour)?, half.as_str()) {
        (hour, "" | "h") => hour,
        (12, "am") => 0,
        (12, "pm") => 12,
        (hour @ 1..=11, "am") => hour,
        (hour @ 1..=11, "pm") => hour + 12,
        _ => return None,
    };
    let bare = half.is_empty() && minute.is_empty();
    Some((NaiveTime::from_hms_opt(hour, minutes, 0)?, bare))
}

/// The number of a day in its month: `14`, `14th`.
fn nth(word: &str) -> Option<u32> {
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    if !matches!(&word[digits.len()..], "" | "st" | "nd" | "rd" | "th") || digits.len() > 2 {
        return None;
    }
    digits.parse().ok()
}

impl Clock {
    /// A text with a moment at its end, or at its beginning: "call Bia tomorrow at 9", "in 20 minutes call Bia". The
    /// text without it, and when it is. What is over already is said, not kept.
    pub fn find(&self, text: &str) -> Res<(String, i64)> {
        let words: Vec<&str> = text.split_whitespace().collect();
        let small: Vec<String> = words
            .iter()
            .map(|w| w.trim_end_matches([',', '.', '!', ';']).to_lowercase())
            .collect();
        let small: Vec<&str> = small.iter().map(String::as_str).collect();
        // The longest that is one: "on monday at 9" and not "at 9".
        let end = (0..words.len())
            .find_map(|from| Some((&words[..from], self.moment_in(&small[from..])?)));
        let found = end.or_else(|| {
            (1..words.len())
                .rev()
                .find_map(|to| Some((&words[to..], self.moment_in(&small[..to])?)))
        });
        let (rest, at) = found.ok_or_else(say_when)?;
        let rest = match rest {
            ["to" | "that", rest @ ..] => rest,
            rest => rest,
        };
        Ok((rest.join(" "), self.ahead(at)?))
    }

    /// Until when, as somebody says how long they want quiet: "1h", "until tomorrow", "until 15:30".
    pub fn read_until(&self, text: &str) -> Res<i64> {
        let text = text.to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        let words = match words.as_slice() {
            ["for" | "until", rest @ ..] => rest,
            all => all,
        };
        let at = length(words)
            .and_then(|length| self.after(length))
            .or_else(|| self.moment_in(words))
            .ok_or_else(|| {
                ChatError::invalid("Say how long, like: 30m, 1h, until 15:30, until tomorrow.")
            })?;
        self.ahead(at)
    }

    fn ahead(&self, at: i64) -> Res<i64> {
        if at > self.now {
            Ok(at)
        } else {
            Err(ChatError::invalid("That time has passed."))
        }
    }

    /// Hours are as long as they are; days go by the clock on the wall, also when it is set in between.
    fn after(&self, length: i64) -> Option<i64> {
        let days = length / DAY;
        let wall = self.there(self.now).naive_local();
        let day = wall.checked_add_days(Days::new(u64::try_from(days).ok()?))?;
        let from = if days > 0 { self.at(day) } else { self.now };
        Some(from + length % DAY)
    }

    /// The moment that these words are, all of them.
    fn moment_in(&self, words: &[&str]) -> Option<i64> {
        if let ["in", rest @ ..] = words {
            // "in 2 days at 9"
            let at = rest.iter().position(|w| *w == "at").unwrap_or(rest.len());
            let later = self.after(length(&rest[..at])?)?;
            return if at == rest.len() {
                Some(later)
            } else {
                let day = self.there(later).date_naive();
                Some(self.at(day.and_time(self.time_in(&rest[at..], true)?)))
            };
        }
        // A day, a time, or both in either order.
        if let Some(day) = self.day_in(words) {
            let nine = (!day.needs_time).then(nine)?;
            return Some(self.at(day.date.and_time(nine)));
        }
        if let Some(time) = self.time_in(words, false) {
            let today = self.at(self.today().and_time(time));
            return Some(if today > self.now {
                today
            } else {
                self.at(self.day(1).and_time(time))
            });
        }
        (1..words.len()).find_map(|cut| {
            let (first, last) = words.split_at(cut);
            let (day, time) = match self.day_in(first) {
                Some(day) => (day, self.time_in(last, true)?),
                None => (self.day_in(last)?, self.time_in(first, true)?),
            };
            Some(self.at(day.date.and_time(time)))
        })
    }

    /// `beside`: a day stands next to it, so that a number alone is a time.
    fn time_in(&self, words: &[&str], beside: bool) -> Option<NaiveTime> {
        let (said, words) = match words {
            ["at", rest @ ..] => (true, rest),
            all => (false, all),
        };
        let (found, bare) = match words {
            [one] => time(one)?,
            [one, half @ ("am" | "pm" | "a.m" | "p.m")] => time(&format!("{one}{half}"))?,
            _ => return None,
        };
        (said || beside || !bare).then_some(found)
    }

    fn day_in(&self, words: &[&str]) -> Option<NamedDay> {
        let day = |date| NamedDay {
            date,
            needs_time: false,
        };
        match words {
            ["today"] => Some(NamedDay {
                date: self.today(),
                needs_time: true,
            }),
            ["tomorrow"] => Some(day(self.day(1))),
            ["on" | "next", rest @ ..] => match rest {
                ["today" | "tomorrow" | "on" | "next", ..] => None,
                rest => self.day_in(rest),
            },
            [one] => {
                if let Ok(weekday) = one.parse::<Weekday>() {
                    let ahead = weekday.days_since(self.today().weekday());
                    // On a Monday, "monday" is the next one.
                    let ahead = if ahead == 0 { 7 } else { ahead };
                    return Some(day(self.day(u64::from(ahead))));
                }
                let date = NaiveDate::parse_from_str(one, "%Y-%m-%d").ok();
                date.filter(|d| self.near(*d)).map(day)
            }
            [one, other] => self.date_in(one, other, None).map(day),
            [one, other, year] if year.len() == 4 => {
                self.date_in(one, other, year.parse().ok()).map(day)
            }
            _ => None,
        }
    }

    /// "14 january", "january 14": without a year, the next one.
    fn date_in(&self, one: &str, other: &str, year: Option<i32>) -> Option<NaiveDate> {
        let (number, name) = match nth(one) {
            Some(number) => (number, other),
            None => (nth(other)?, one),
        };
        let month = name.parse::<Month>().ok()?.number_from_month();
        let today = self.today();
        let first = year.unwrap_or(today.year());
        let date = NaiveDate::from_ymd_opt(first, month, number)?;
        let date = if year.is_none() && date < today {
            NaiveDate::from_ymd_opt(first + 1, month, number)?
        } else {
            date
        };
        Some(date).filter(|d| self.near(*d))
    }

    fn near(&self, date: NaiveDate) -> bool {
        (date - self.today()).num_days() <= FARTHEST_DAYS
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

    /// Wednesday 30 December 2026, 14:20 in São Paulo.
    fn typed(text: &str) -> Result<(String, String), String> {
        let clock = clock("2026-12-30T17:20:00Z", "America/Sao_Paulo");
        match clock.find(text) {
            Ok((rest, at)) => Ok((rest, clock.moment(at).local)),
            Err(error) => Err(error.message),
        }
    }

    #[test]
    fn typed_words_say_when() {
        for (text, rest, when) in [
            ("call Bia in 20 minutes", "call Bia", "2026-12-30T14:40"),
            ("call Bia in 20min", "call Bia", "2026-12-30T14:40"),
            ("in 2 hours call Bia", "call Bia", "2026-12-30T16:20"),
            ("in an hour", "", "2026-12-30T15:20"),
            ("in half an hour", "", "2026-12-30T14:50"),
            ("x in 1h30", "x", "2026-12-30T15:50"),
            ("x in 1 hour and 10 minutes", "x", "2026-12-30T15:30"),
            ("x in 3 days", "x", "2027-01-02T14:20"),
            ("x in 2 days at 8", "x", "2027-01-01T08:00"),
            ("x in a week", "x", "2027-01-06T14:20"),
            ("x at 15:30", "x", "2026-12-30T15:30"),
            ("x at 9", "x", "2026-12-31T09:00"),
            ("x 9pm", "x", "2026-12-30T21:00"),
            ("x at 9 pm", "x", "2026-12-30T21:00"),
            ("x at 12am", "x", "2026-12-31T00:00"),
            ("x at noon", "x", "2026-12-31T12:00"),
            ("x tomorrow", "x", "2026-12-31T09:00"),
            ("x tomorrow at 9", "x", "2026-12-31T09:00"),
            ("x at 9:30 tomorrow", "x", "2026-12-31T09:30"),
            ("x tomorrow 17:45", "x", "2026-12-31T17:45"),
            ("x today at 18h", "x", "2026-12-30T18:00"),
            ("x Monday", "x", "2027-01-04T09:00"),
            ("x on friday at 8:15.", "x", "2027-01-01T08:15"),
            ("x next wed", "x", "2027-01-06T09:00"),
            ("x on 14 January", "x", "2027-01-14T09:00"),
            ("x january 14th at 10", "x", "2027-01-14T10:00"),
            ("x 2027-01-14 at 10:00", "x", "2027-01-14T10:00"),
            ("tomorrow at 9 to call Bia", "call Bia", "2026-12-31T09:00"),
            ("to call Bia at 15:30", "call Bia", "2026-12-30T15:30"),
            // What is no time stays in the words.
            ("buy 9 chairs tomorrow", "buy 9 chairs", "2026-12-31T09:00"),
            (
                "read the 2 pages at 16:00",
                "read the 2 pages",
                "2026-12-30T16:00",
            ),
            (
                "olá, café às nove in 5 minutes",
                "olá, café às nove",
                "2026-12-30T14:25",
            ),
        ] {
            assert_eq!(typed(text), Ok((rest.into(), when.into())), "{text}");
        }
    }

    #[test]
    fn what_says_no_time_gets_a_hint() {
        for text in [
            "",
            "call Bia",
            "buy 9",
            "x today",
            "x in minutes",
            "x in 20",
            "x in 99999 days",
            "x at 25:00",
            "x at 9:5",
            "x at 13pm",
            "x at 0am",
            "x on 31 february",
            "x 2099-01-01",
            "x in 0 minutes",
        ] {
            assert_eq!(typed(text), Err(SAY_WHEN.into()), "{text}");
        }
        assert_eq!(typed("x today at 8"), Err("That time has passed.".into()));
    }

    #[test]
    fn typed_times_when_the_clocks_are_set() {
        // It is 1:30 twice that night; two days later the clock on the wall shows the same.
        let autumn = clock("2027-10-30T12:00:00Z", "Europe/Lisbon");
        let typed = |text: &str| autumn.find(text).unwrap().1;
        assert_eq!(typed("x in 2 days"), at("2027-11-01T13:00:00Z"));
        assert_eq!(typed("x in 23 hours"), at("2027-10-31T11:00:00Z"));
        assert_eq!(typed("x tomorrow at 9"), at("2027-10-31T09:00:00Z"));
    }

    #[test]
    fn how_long() {
        let clock = clock("2026-12-30T17:20:00Z", "America/Sao_Paulo");
        let until = |text: &str| clock.read_until(text).map(|at| clock.moment(at).local);
        for (text, when) in [
            ("1h", "2026-12-30T15:20"),
            ("30 minutes", "2026-12-30T14:50"),
            ("for 2 hours", "2026-12-30T16:20"),
            ("until 15:30", "2026-12-30T15:30"),
            ("until tomorrow", "2026-12-31T09:00"),
            ("Monday", "2027-01-04T09:00"),
        ] {
            assert_eq!(until(text).unwrap(), when, "{text}");
        }
        for text in ["", "a while", "30", "until"] {
            assert!(until(text).is_err(), "{text}");
        }
    }
}
