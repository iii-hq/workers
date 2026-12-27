//! When a limit resets, as agents write it.

use std::time::SystemTime;

/// An RFC 3339 time (`2026-10-06T18:00:00Z`) in milliseconds since the epoch.
pub(super) fn rfc3339_ms(text: &str) -> Option<u64> {
    let number = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        let digits = part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok())?
    };
    let bytes = text.as_bytes();
    let marked = |at: usize, marks: &[u8]| bytes.get(at).is_some_and(|b| marks.contains(b));
    if !(marked(4, b"-")
        && marked(7, b"-")
        && marked(10, b"Tt ")
        && marked(13, b":")
        && marked(16, b":"))
    {
        return None;
    }
    let (year, month, day) = (number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let (hour, minute, second) = (number(11, 13)?, number(14, 16)?, number(17, 19)?);
    if !is_date(year, month, day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut rest = 19;
    let mut millis = 0;
    if marked(rest, b".") {
        let digits = bytes[rest + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        let kept = digits.min(3);
        millis = number(rest + 1, rest + 1 + kept)? * 10_i64.pow(3 - kept as u32);
        rest += 1 + digits;
    }
    let offset_minutes = match text.get(rest..)? {
        "Z" | "z" => 0,
        zone if zone.len() == 6 && marked(rest, b"+-") && marked(rest + 3, b":") => {
            let (hours, minutes) = (number(rest + 1, rest + 3)?, number(rest + 4, rest + 6)?);
            if hours > 23 || minutes > 59 {
                return None;
            }
            let ahead = hours * 60 + minutes;
            if marked(rest, b"-") { -ahead } else { ahead }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * 86_400
        + hour * 3600
        + (minute - offset_minutes) * 60
        + second;
    u64::try_from(seconds * 1000 + millis).ok()
}

/// Whether the calendar has that day.
fn is_date(year: i64, month: i64, day: i64) -> bool {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    (1..=days).contains(&day)
}

/// The day counted from 1970-01-01 (Howard Hinnant's `days_from_civil`); the
/// other way round is `uploads::civil_from_days`.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The end of the minute Codex names in "Try again at 6:49 AM." or "… or try again at
/// Dec 27th, 2026 6:49 AM.", without the date when it is `now`'s
/// (`format_retry_timestamp` in Codex's `protocol/src/error.rs`). Read in the
/// worker's time zone, which is Codex's unless one of them has a `TZ` of its own. Only that
/// form, at the end of the sentence.
pub(super) fn codex_ms(sentence: &str, now: SystemTime) -> Option<u64> {
    let (_, at) = sentence.trim_end().rsplit_once("ry again at ")?;
    let words: Vec<&str> = at.strip_suffix('.')?.split(' ').collect();
    let (date, clock, half) = match words[..] {
        [clock, half] => (today(now)?, clock, half),
        [month, day, year, clock, half] => {
            let names = "JanFebMarAprMayJunJulAugSepOctNovDec";
            let month = names
                .as_bytes()
                .chunks(3)
                .position(|m| m == month.as_bytes());
            let day = day.strip_suffix(',')?;
            let day = day.trim_end_matches(|c: char| c.is_ascii_alphabetic());
            let date = (year.parse().ok()?, month? as i32 + 1, day.parse().ok()?);
            (date, clock, half)
        }
        _ => return None,
    };
    let (hour, minute) = clock.split_once(':')?;
    let (hour, minute): (i32, i32) = (hour.parse().ok()?, minute.parse().ok()?);
    if !(1..=12).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    let hour = match half {
        "AM" => hour % 12,
        "PM" => hour % 12 + 12,
        _ => return None,
    };
    // It leaves the seconds out: at the start of that minute the limit still holds.
    local_ms(date, hour, minute + 1)
}

/// The day of `now` in the machine's time zone: year, month, day.
#[cfg(unix)]
fn today(now: SystemTime) -> Option<(i32, i32, i32)> {
    let seconds = now.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    let seconds = seconds.try_into().ok()?;
    // SAFETY: `tm` is plain data, for which zeros are valid, and both pointers live.
    let day = unsafe {
        let mut day: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&seconds, &mut day).is_null()).then_some(day)?
    };
    Some((day.tm_year + 1900, day.tm_mon + 1, day.tm_mday))
}

/// A time in the machine's time zone. `minute` may be 60.
#[cfg(unix)]
fn local_ms((year, month, day): (i32, i32, i32), hour: i32, minute: i32) -> Option<u64> {
    if !(1970..=9999).contains(&year) || !is_date(year.into(), month.into(), day.into()) {
        return None;
    }
    // SAFETY: `tm` is plain data, for which zeros are valid, and the pointer lives.
    let seconds = unsafe {
        let mut at: libc::tm = std::mem::zeroed();
        (at.tm_year, at.tm_mon, at.tm_mday) = (year - 1900, month - 1, day);
        (at.tm_hour, at.tm_min) = (hour, minute);
        // Whether it is summer time then is for the time zone to say.
        at.tm_isdst = -1;
        libc::mktime(&mut at)
    };
    u64::try_from(seconds).ok()?.checked_mul(1000)
}

// shortcut: off Unix a time in words is not read, and the turn fails with them alone.
#[cfg(not(unix))]
fn today(_: SystemTime) -> Option<(i32, i32, i32)> {
    None
}

#[cfg(not(unix))]
fn local_ms(_: (i32, i32, i32), _: i32, _: i32) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_times_are_read_with_fractions_and_offsets() {
        for (text, ms) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2000-02-29T23:59:59Z", 951_868_799_000),
            ("2026-10-06T18:00:00Z", 1_791_309_600_000),
            ("2026-10-06t18:00:00z", 1_791_309_600_000),
            ("2026-10-06T18:00:00.5Z", 1_791_309_600_500),
            ("2026-10-06T18:00:00.123456Z", 1_791_309_600_123),
            ("2026-10-06T20:00:00+02:00", 1_791_309_600_000),
            ("2026-10-06T12:30:00-05:30", 1_791_309_600_000),
        ] {
            assert_eq!(rfc3339_ms(text), Some(ms), "{text}");
        }
        for text in [
            "",
            "2026-10-06",
            "2026-10-06T18:00:00",
            "2026-10-06T18:00:00.Z",
            "2026-10-06T18:00Z",
            "2026-13-06T18:00:00Z",
            "2026-02-29T18:00:00Z",
            "2026-04-31T18:00:00Z",
            "2026-10-06T18:00:00+99:99",
            "2026-10-06T25:00:00Z",
            "2026-10-06T18:00:00+2:00",
            "2026-10-06T18:00:00Zulu",
            "+026-10-06T18:00:00Z",
            "1969-12-31T23:59:59Z",
            "zwölf Uhr, wie immer",
        ] {
            assert_eq!(rfc3339_ms(text), None, "{text}");
        }
    }

    /// 2026-12-27, noon in the machine's time zone.
    #[cfg(unix)]
    fn noon() -> SystemTime {
        let ms = local_ms((2026, 12, 27), 12, 0).unwrap();
        SystemTime::UNIX_EPOCH + std::time::Duration::from_millis(ms)
    }

    #[cfg(unix)]
    #[test]
    fn the_time_in_codexs_sentence_is_the_machines() {
        for (sentence, date, hour, minute) in [
            (
                "You've hit your usage limit. Try again at 6:49 PM.",
                (2026, 12, 27),
                18,
                50,
            ),
            (
                "Buy more credits or try again at 12:05 AM.",
                (2026, 12, 27),
                0,
                6,
            ),
            ("Limit. Try again at 12:59 PM.", (2026, 12, 27), 13, 0),
            (
                "Limit. Try again at Dec 31st, 2026 11:59 PM.",
                (2027, 1, 1),
                0,
                0,
            ),
            (
                "Limit. Try again at Jan 2nd, 2027 7:16 AM.",
                (2027, 1, 2),
                7,
                17,
            ),
            (
                "Limit. Try again at Jul 13th, 2027 7:16 AM.",
                (2027, 7, 13),
                7,
                17,
            ),
        ] {
            let at = local_ms(date, hour, minute);
            assert!(at.is_some());
            assert_eq!(codex_ms(sentence, noon()), at, "{sentence}");
        }
    }

    #[test]
    fn no_other_words_are_a_time() {
        for sentence in [
            "",
            "You've hit your usage limit.",
            "You've hit your usage limit. Try again later.",
            "Try again at 6:49 AM",
            "Try again at 6:49.",
            "Try again at 18:49 PM.",
            "Try again at 6:60 AM.",
            "Try again at 6:49 AM or buy credits.",
            "Try again at Foo 27th, 2026 6:49 AM.",
            "Try again at Dec 0th, 2026 6:49 AM.",
            "Try again at Feb 30th, 2027 6:49 AM.",
            "Try again at Dec 27th 2026 6:49 AM.",
            "Try again at Dec 27th, 6:49 AM.",
            "Try again at noon today.",
        ] {
            assert_eq!(codex_ms(sentence, SystemTime::now()), None, "{sentence}");
        }
    }
}
