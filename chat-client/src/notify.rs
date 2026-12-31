//! Of what a person is told, and when not.
//!
//! One rule for every message that comes in ([`tells`]), and one for the hours
//! in which nothing is told ([`quiet`]). A message nobody is told of still
//! counts in the list, unless its conversation is muted.

use chrono::{Datelike, Days, NaiveTime};

use crate::core::Core;
use crate::now_ms;
use crate::personal::{Level, PREFS, Prefs, Quiet};
use crate::when::Clock;

/// How a message names the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    No,
    /// By their name, or with everybody: `@channel`.
    Yes,
    /// With who is there now: `@here`.
    Here,
}

/// A message of somebody else that is not read yet, in a conversation the person is in.
#[derive(Debug, Clone, Copy)]
pub struct Case {
    /// The one chosen for the conversation.
    pub level: Option<Level>,
    /// That of the person's preferences.
    pub usual: Option<Level>,
    pub muted: bool,
    pub direct: bool,
    pub named: Named,
    /// They are at one of their machines, and not shown as away.
    pub active: bool,
    /// It says one of the words they want to be told of.
    pub keyword: bool,
    /// It is an answer in a thread, and whether they are in that one.
    pub thread: Option<bool>,
}

/// Whether the person is told of it, when it is no quiet hour.
pub fn tells(case: Case) -> bool {
    let named = match case.named {
        Named::No => false,
        Named::Yes => true,
        Named::Here => case.active,
    };
    let level = case.level.or(case.usual).unwrap_or(Level::Mentions);
    let in_thread = case.thread == Some(true);
    match level {
        Level::Nothing => false,
        _ if named => true,
        _ if case.muted => false,
        _ if case.keyword || in_thread => true,
        // Threads one is not in are for who is in them.
        Level::All => case.thread.is_none() || case.direct,
        // "Mentions and direct messages" for all of them; chosen for this very one, it means what it says.
        Level::Mentions => case.direct && case.level.is_none(),
    }
}

/// Until when these hours last, when it is one of them now. Each begins on one of the days, and may end on the next: at
/// that time as the clock on the wall shows it, also in a night in which it is set.
pub fn quiet(hours: &Quiet, clock: &Clock) -> Option<i64> {
    let time = |text: &str| NaiveTime::parse_from_str(text, "%H:%M").ok();
    let (from, to) = (time(&hours.from)?, time(&hours.to)?);
    let today = clock.today();
    let begins = [today.checked_sub_days(Days::new(1)), Some(today)];
    begins
        .into_iter()
        .flatten()
        .filter(|day| {
            let day = day.weekday().number_from_monday();
            !hours.off && hours.days.iter().any(|d| u32::from(*d) == day)
        })
        .filter_map(|day| {
            let end = if to <= from { day.succ_opt()? } else { day };
            Some((clock.at(day.and_time(from)), clock.at(end.and_time(to))))
        })
        .filter(|(from, to)| (*from..*to).contains(&clock.now))
        .map(|(_, to)| to)
        .max()
}

/// The person's preferences, on whichever machine they set them.
pub fn prefs(core: &Core) -> Prefs {
    let prefs = core.store.personal_as(PREFS).ok().flatten();
    prefs.unwrap_or_default()
}

/// Whether nothing is told now: they paused it, or it is one of their quiet hours where they are.
pub fn is_quiet(core: &Core, prefs: &Prefs) -> bool {
    let now = now_ms();
    if prefs.paused_until.is_some_and(|until| until > now) {
        return true;
    }
    let Some(hours) = &prefs.quiet else {
        return false;
    };
    let here = core.around.zone.as_str();
    [here, &hours.zone, "UTC"]
        .into_iter()
        .find_map(|zone| Clock::new(now, zone, false).ok())
        .is_some_and(|clock| quiet(hours, &clock).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAIN: Case = Case {
        level: None,
        usual: None,
        muted: false,
        direct: false,
        named: Named::No,
        active: true,
        keyword: false,
        thread: None,
    };

    #[test]
    fn what_a_person_is_told_of() {
        use Level::{All, Mentions, Nothing};
        let set = |level| Case {
            level: Some(level),
            ..PLAIN
        };
        let usual = |level| Case {
            usual: Some(level),
            ..PLAIN
        };
        let named = |case| Case {
            named: Named::Yes,
            ..case
        };
        let here = |active, case| Case {
            named: Named::Here,
            active,
            ..case
        };
        let word = |case| Case {
            keyword: true,
            ..case
        };
        let direct = |case| Case {
            direct: true,
            ..case
        };
        let muted = |case| Case {
            muted: true,
            ..case
        };
        let thread = |mine, case| Case {
            thread: Some(mine),
            ..case
        };
        let table = [
            // Nobody chose anything: mentions, direct messages, and threads one is in.
            ("a message in a channel", PLAIN, false),
            ("a mention", named(PLAIN), true),
            ("@here, at the machine", here(true, PLAIN), true),
            ("@here, away", here(false, PLAIN), false),
            ("a keyword", word(PLAIN), true),
            ("a direct message", direct(PLAIN), true),
            ("a thread they are in", thread(true, PLAIN), true),
            ("a thread of others", thread(false, PLAIN), false),
            // Everything.
            ("all: a message", set(All), true),
            ("all: @here, away", here(false, set(All)), true),
            ("all: a thread of others", thread(false, set(All)), false),
            ("all as usual: a message", usual(All), true),
            // The one of the conversation goes before the usual one.
            (
                "mentions here, all as usual",
                {
                    let mut c = set(Mentions);
                    c.usual = Some(All);
                    c
                },
                false,
            ),
            (
                "all here, nothing as usual",
                {
                    let mut c = set(All);
                    c.usual = Some(Nothing);
                    c
                },
                true,
            ),
            (
                "mentions as usual: a direct message",
                direct(usual(Mentions)),
                true,
            ),
            (
                "mentions for this one: a direct message",
                direct(set(Mentions)),
                false,
            ),
            (
                "mentions for this one: named in it",
                named(direct(set(Mentions))),
                true,
            ),
            // Nothing is nothing.
            ("nothing: a mention", named(set(Nothing)), false),
            ("nothing: a keyword", word(set(Nothing)), false),
            ("nothing: a direct message", direct(set(Nothing)), false),
            ("nothing: their thread", thread(true, set(Nothing)), false),
            (
                "nothing as usual: a direct message",
                direct(usual(Nothing)),
                false,
            ),
            ("nothing as usual: a mention", named(usual(Nothing)), false),
            // Only a mention goes through a mute.
            ("muted: a message", muted(set(All)), false),
            ("muted: a direct message", muted(direct(PLAIN)), false),
            ("muted: a keyword", muted(word(PLAIN)), false),
            ("muted: their thread", muted(thread(true, PLAIN)), false),
            ("muted: a mention", muted(named(PLAIN)), true),
            ("muted: @here, away", muted(here(false, PLAIN)), false),
            (
                "muted, nothing: a mention",
                muted(named(set(Nothing))),
                false,
            ),
        ];
        for (what, case, told) in table {
            assert_eq!(tells(case), told, "{what}");
        }
    }

    fn at(utc: &str) -> i64 {
        let at = utc.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        at.timestamp_millis()
    }

    fn hours(days: &[u8], from: &str, to: &str) -> Quiet {
        Quiet {
            days: days.to_vec(),
            from: from.into(),
            to: to.into(),
            zone: String::new(),
            off: false,
        }
    }

    fn until(hours: &Quiet, now: &str, zone: &str) -> Option<i64> {
        quiet(hours, &Clock::new(at(now), zone, false).unwrap())
    }

    /// 1 January 2027 is a Friday.
    #[test]
    fn quiet_hours_go_over_midnight() {
        const ZONE: &str = "America/Sao_Paulo";
        let nights = hours(&[1, 2, 3, 4, 5], "22:00", "08:00");
        let end = Some(at("2027-01-02T11:00:00Z"));
        for (now, expected) in [
            ("2027-01-02T00:59:00Z", None), // Friday, 21:59
            ("2027-01-02T01:00:00Z", end),  // Friday, 22:00
            ("2027-01-02T03:00:00Z", end),  // Saturday, 0:00: still Friday's night
            ("2027-01-02T10:59:00Z", end),  // Saturday, 7:59
            ("2027-01-02T11:00:00Z", None), // Saturday, 8:00
            ("2027-01-03T02:00:00Z", None), // Saturday, 23:00: not one of the days
        ] {
            assert_eq!(until(&nights, now, ZONE), expected, "{now}");
        }
        let lunch = hours(&[5], "12:00", "13:00");
        assert!(until(&lunch, "2027-01-01T15:30:00Z", ZONE).is_some());
        assert!(until(&lunch, "2027-01-01T16:00:00Z", ZONE).is_none());
        // The whole day, and the next one after it.
        let weekend = hours(&[6, 7], "00:00", "00:00");
        assert!(until(&weekend, "2027-01-02T03:00:00Z", ZONE).is_some());
        assert!(until(&weekend, "2027-01-04T02:59:00Z", ZONE).is_some());
        assert!(until(&weekend, "2027-01-04T03:00:00Z", ZONE).is_none());
        // The same moment is night in one place only.
        assert!(until(&nights, "2027-01-01T23:00:00Z", "Europe/Lisbon").is_some());
        assert!(until(&nights, "2027-01-01T23:00:00Z", ZONE).is_none());

        let mut off = nights.clone();
        off.off = true;
        assert_eq!(until(&off, "2027-01-02T03:00:00Z", ZONE), None);
        for (from, to) in [("", ""), ("25:00", "08:00"), ("22:00", "soon")] {
            let wrong = hours(&[1, 2, 3, 4, 5, 6, 7], from, to);
            assert_eq!(until(&wrong, "2027-01-02T03:00:00Z", ZONE), None);
        }
    }

    /// Clocks go forward in Lisbon on Sunday 28 March 2027 at 1:00, and back on 31 October at 2:00.
    #[test]
    fn quiet_hours_end_by_the_clock_on_the_wall() {
        const ZONE: &str = "Europe/Lisbon";
        let nights = hours(&[6], "22:00", "08:00");
        let spring = Some(at("2027-03-28T07:00:00Z"));
        assert_eq!(until(&nights, "2027-03-27T22:00:00Z", ZONE), spring);
        assert_eq!(until(&nights, "2027-03-28T06:59:00Z", ZONE), spring);
        assert_eq!(until(&nights, "2027-03-28T07:00:00Z", ZONE), None);
        let autumn = Some(at("2027-10-31T08:00:00Z"));
        assert_eq!(until(&nights, "2027-10-30T21:00:00Z", ZONE), autumn);
        assert_eq!(until(&nights, "2027-10-31T07:59:00Z", ZONE), autumn);
        // 1:30 comes twice that night. What begins with the first goes on through the second.
        let early = hours(&[7], "01:30", "03:00");
        let end = Some(at("2027-10-31T03:00:00Z"));
        assert_eq!(until(&early, "2027-10-31T00:30:00Z", ZONE), end);
        assert_eq!(until(&early, "2027-10-31T01:15:00Z", ZONE), end);
    }
}
